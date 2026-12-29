//! What a glTF file says of itself, read from its own JSON: what a web
//! viewer or an engine needs of it and Blender does not keep on import
//! (tangents, compression, the format of its pictures).

use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gltf {
    /// The pieces its meshes are drawn in.
    pub primitives: u64,
    pub without_tangents: u64,
    pub without_second_uv: u64,
    /// Its geometry is compressed with Draco.
    pub draco: bool,
    /// Its geometry is compressed with meshopt.
    pub meshopt: bool,
    /// The format of each of its pictures: `png`, `jpeg`, `webp`, `ktx2`.
    pub pictures: Vec<String>,
    /// The joints of its skeletons: with none, nothing in it bends.
    pub joints: usize,
    /// The names of its animations.
    pub animations: Vec<String>,
}

/// Whether the path is named `.glb` or `.gltf`.
pub fn is_gltf(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "glb" | "gltf"))
}

/// The JSON of a `.gltf`, or of the first chunk of a `.glb`.
fn json(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read the file: {e}"))?;
    let text = if bytes.starts_with(b"glTF") {
        let length = bytes.get(12..16).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        let chunk = length.and_then(|n| bytes.get(20..20 + n));
        chunk.filter(|_| bytes.get(16..20) == Some(b"JSON")).ok_or("not a glTF binary: its first chunk is not JSON")?
    } else {
        &bytes[..]
    };
    serde_json::from_slice(text).map_err(|e| format!("its glTF JSON does not read: {e}"))
}

/// What a glTF file says of itself: its primitives, compression and pictures.
///
/// # Errors
///
/// When the file's JSON cannot be read.
pub fn read(path: &Path) -> Result<Gltf, String> {
    let doc = json(path)?;
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let uses = |name: &str| list(&doc["extensionsUsed"]).iter().any(|e| e == name);
    let mut found =
        Gltf { draco: uses("KHR_draco_mesh_compression"), meshopt: uses("EXT_meshopt_compression"), ..Gltf::default() };
    for mesh in list(&doc["meshes"]) {
        for primitive in list(&mesh["primitives"]) {
            found.primitives += 1;
            found.without_tangents += u64::from(primitive["attributes"]["TANGENT"].is_null());
            found.without_second_uv += u64::from(primitive["attributes"]["TEXCOORD_1"].is_null());
        }
    }
    for picture in list(&doc["images"]) {
        let named = picture["mimeType"].as_str().map(|m| m.trim_start_matches("image/").to_string());
        let by_name = picture["uri"].as_str().filter(|u| !u.starts_with("data:")).and_then(|u| u.rsplit('.').next());
        let format = named.or_else(|| by_name.map(str::to_ascii_lowercase)).unwrap_or_else(|| "unknown".into());
        found.pictures.push(if format == "jpg" { "jpeg".into() } else { format });
    }
    found.joints = list(&doc["skins"]).iter().map(|skin| list(&skin["joints"]).len()).sum();
    for animation in list(&doc["animations"]) {
        found.animations.push(animation["name"].as_str().unwrap_or("unnamed").to_string());
    }
    Ok(found)
}

impl Gltf {
    /// The glTF's facts in one line, for the model.
    pub fn told(&self) -> String {
        let mut formats = self.pictures.clone();
        formats.sort();
        formats.dedup();
        format!(
            "glTF: {} primitive(s), {} without tangents, {} without a second UV; geometry {}; {} picture(s){}; {}; {}",
            self.primitives,
            self.without_tangents,
            self.without_second_uv,
            match (self.draco, self.meshopt) {
                (true, _) => "compressed with Draco",
                (_, true) => "compressed with meshopt",
                _ => "not compressed",
            },
            self.pictures.len(),
            if formats.is_empty() { String::new() } else { format!(" ({})", formats.join(", ")) },
            if self.joints == 0 { "no skeleton".into() } else { format!("a skeleton of {} joint(s)", self.joints) },
            if self.animations.is_empty() {
                "no animations".into()
            } else {
                format!("animations: {}", self.animations.join(", "))
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gltf_file_says_what_a_viewer_needs_of_it() {
        let tmp = tempfile::tempdir().unwrap();
        let doc = serde_json::json!({
            "extensionsUsed": ["KHR_draco_mesh_compression"],
            "meshes": [{"primitives": [
                {"attributes": {"POSITION": 0, "TANGENT": 1, "TEXCOORD_0": 2, "TEXCOORD_1": 3}},
                {"attributes": {"POSITION": 4}}
            ]}],
            "images": [{"mimeType": "image/webp"}, {"uri": "wall.JPG"}, {"uri": "data:image/png;base64,AAAA"}],
            "skins": [{"joints": [1, 2, 3]}],
            "animations": [{"name": "walk"}, {}]
        });
        let text = serde_json::to_vec(&doc).unwrap();
        let plain = tmp.path().join("a.gltf");
        std::fs::write(&plain, &text).unwrap();
        let found = read(&plain).unwrap();
        assert_eq!((found.primitives, found.without_tangents, found.without_second_uv), (2, 1, 1));
        assert!(found.draco && !found.meshopt);
        assert_eq!(found.pictures, ["webp", "jpeg", "unknown"]);
        // The same in a binary file: a header, then the JSON chunk.
        let mut glb = b"glTF".to_vec();
        glb.extend(2u32.to_le_bytes());
        glb.extend((20 + text.len() as u32).to_le_bytes());
        glb.extend((text.len() as u32).to_le_bytes());
        glb.extend(b"JSON");
        glb.extend(&text);
        let binary = tmp.path().join("a.glb");
        std::fs::write(&binary, glb).unwrap();
        assert_eq!(read(&binary).unwrap(), found);
        assert!(found.told().contains("compressed with Draco"), "{}", found.told());
        assert!(found.told().ends_with("; a skeleton of 3 joint(s); animations: walk, unnamed"), "{}", found.told());
        assert!(Gltf::default().told().ends_with("; no skeleton; no animations"));
        std::fs::write(&binary, b"glTF nothing").unwrap();
        assert!(read(&binary).is_err());
    }
}
