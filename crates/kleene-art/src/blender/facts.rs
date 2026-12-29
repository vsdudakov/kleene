//! What Blender measures of a model file, as kleene's own script reports it (`scripts/facts.py`), and how it is
//! told: each object's size, weight and faults, its unwrap, its skin, and what the file holds beside its meshes.

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Object {
    pub name: String,
    pub vertices: u64,
    pub triangles: u64,
    /// Its faces as they are modelled, and how many of them have four sides.
    #[serde(default)]
    pub faces: u64,
    #[serde(default)]
    pub quads: u64,
    /// Metres, along X, Y and Z of the scene.
    pub size: [f64; 3],
    pub scale: [f64; 3],
    pub rotation: [f64; 3],
    /// Metres from the centre of its bottom to its origin. (A model asked for its origin there moved the mesh, saw
    /// the size and the floor right, and said done with the origin elsewhere.)
    #[serde(default)]
    pub origin: Option<[f64; 3]>,
    /// Edges with a face on one side only: holes in the surface.
    pub open_edges: u64,
    /// Edges more than two faces meet at.
    pub bad_edges: u64,
    pub loose_vertices: u64,
    pub flat_faces: u64,
    pub ngons: u64,
    /// Faces that point into the object.
    pub inward_faces: u64,
    pub uv: bool,
    /// How many UV layers it has (a second one is for baked light or occlusion).
    #[serde(default)]
    pub uv_layers: u64,
    /// The pictures its materials use.
    #[serde(default)]
    pub images: Vec<Texture>,
    /// Faces whose UVs leave the 0 to 1 square.
    pub uv_outside: u64,
    /// How much of what its UVs cover two faces or more share (0 to 1); not measured when they leave the square.
    #[serde(default)]
    pub uv_overlap: Option<f64>,
    pub materials: Vec<String>,
    /// Material slots with no material in them: each is still a draw.
    #[serde(default)]
    pub empty_slots: u64,
    /// Its surface, in square metres.
    #[serde(default)]
    pub area: f64,
    /// The part of the UV square its faces' own areas add up to; none with no UVs.
    #[serde(default)]
    pub uv_area: Option<f64>,
    /// Faces whose unwrap is mirrored.
    #[serde(default)]
    pub uv_mirrored: u64,
    #[serde(default)]
    pub uv_islands: Option<u64>,
    /// The part of the UV square that is covered at all (0 to 1); not measured where the overlap is not.
    #[serde(default)]
    pub uv_used: Option<f64>,
    /// Cubic metres it holds; none where its surface is not closed.
    #[serde(default)]
    pub volume: Option<f64>,
    /// The skeleton that bends it.
    #[serde(default)]
    pub skin: Option<Skin>,
    #[serde(default)]
    pub shape_keys: u64,
    /// The modifiers left on it (a .blend's): what an export applies or loses.
    #[serde(default)]
    pub modifiers: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Texture {
    pub name: String,
    pub size: [u32; 2],
    /// Its file is not where the model says: the material shows pink.
    #[serde(default)]
    pub missing: bool,
}

/// An object as a skeleton bends it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Skin {
    pub skeleton: String,
    pub bones: u64,
    /// Vertices no bone moves.
    pub unweighted: u64,
    /// Vertices more than four bones move.
    pub over_four: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Named {
    pub name: String,
    #[serde(default)]
    pub bones: u64,
    #[serde(default)]
    pub seconds: f64,
}

/// What a file holds beside its meshes.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Holds {
    pub cameras: Vec<String>,
    /// The camera a render is taken from.
    pub camera: Option<String>,
    /// Its lights, by kind.
    pub lights: std::collections::BTreeMap<String, u64>,
    pub skeletons: Vec<Named>,
    pub animations: Vec<Named>,
    /// What is not a mesh (curves, texts), by kind: none of it is in the counts.
    pub others: std::collections::BTreeMap<String, u64>,
    /// Meshes left out of a render, and so of the counts.
    pub hidden_meshes: u64,
    /// Copies an instancer makes (geometry nodes, a collection placed many times), and their triangles.
    pub instances: u64,
    pub instanced_triangles: u64,
    /// Files it takes parts from that are not there.
    pub missing_libraries: Vec<String>,
}

impl Object {
    /// Texels a metre of its surface gets from a texture `side` px wide: what makes two things side by side look
    /// equally sharp. None with no UVs or no surface.
    pub fn density(&self, side: u32) -> Option<f64> {
        let share = self.uv_area.filter(|share| *share > 0.0 && self.area > 0.0)?;
        Some((share / self.area).sqrt() * f64::from(side))
    }

    /// The widest of its textures; 2048 with none.
    pub fn texture_side(&self) -> u32 {
        self.images.iter().map(|t| t.size[0].max(t.size[1])).max().filter(|s| *s > 0).unwrap_or(2048)
    }
}

impl Object {
    /// Whether the mesh is closed: no open or bad edge, no loose vertex.
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.bad_edges == 0 && self.loose_vertices == 0
    }

    /// A scale or rotation left on the object: an engine imports it turned or sized wrong.
    pub fn transformed(&self) -> bool {
        self.scale.iter().any(|s| (s - 1.0).abs() > 1e-4) || self.rotation.iter().any(|r| r.abs() > 1e-4)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Facts {
    pub blender: String,
    pub objects: Vec<Object>,
    /// How much of what the UVs of several objects cover two of them or more share (0 to 1).
    #[serde(default)]
    pub uv_together: Option<f64>,
    /// Metres, of all of it.
    pub size: [f64; 3],
    /// Its lowest corner.
    pub low: [f64; 3],
    pub triangles: u64,
    pub vertices: u64,
    #[serde(default)]
    pub holds: Holds,
}

/// Metres as millimetres, to one place.
pub(super) fn mm(metres: f64) -> String {
    format!("{:.1}", metres * 1000.0)
}

impl Facts {
    /// The materials of all its objects, each once.
    pub fn materials(&self) -> Vec<&str> {
        let mut all: Vec<&str> = self.objects.iter().flat_map(|o| o.materials.iter().map(String::as_str)).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The pictures its materials use, each once.
    pub fn textures(&self) -> Vec<&Texture> {
        let mut all: Vec<&Texture> = self.objects.iter().flat_map(|o| o.images.iter()).collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all.dedup_by(|a, b| a.name == b.name);
        all
    }

    /// The facts as the model is told them.
    pub fn told(&self) -> String {
        let mut lines = vec![format!(
            "Size {} x {} x {} mm (X width, Y depth, Z height); lowest point at Z {} mm; {} triangles, {} vertices, {} mesh object(s). Measured by Blender {}.",
            mm(self.size[0]),
            mm(self.size[1]),
            mm(self.size[2]),
            mm(self.low[2]),
            self.triangles,
            self.vertices,
            self.objects.len(),
            self.blender
        )];
        let materials = self.materials();
        if !materials.is_empty() {
            lines.push(format!("{} material(s): {}.", materials.len(), materials.join(", ")));
        }
        let textures = self.textures();
        if !textures.is_empty() {
            let listed: Vec<String> = textures
                .iter()
                .map(|t| {
                    let fault = if t.missing {
                        " (its file is missing: pink)"
                    } else if !t.size.iter().all(|s| s.is_power_of_two()) {
                        " (not a power of two)"
                    } else {
                        ""
                    };
                    format!("{} {}x{}{fault}", t.name, t.size[0], t.size[1])
                })
                .collect();
            // (Uncompressed, with its smaller copies: a third more than its pixels.)
            let bytes: u64 = textures.iter().map(|t| u64::from(t.size[0]) * u64::from(t.size[1]) * 4 * 4 / 3).sum();
            lines.push(format!(
                "{} texture(s), about {:.0} MB of video memory uncompressed: {}.",
                textures.len(),
                bytes as f64 / 1_048_576.0,
                listed.join(", ")
            ));
        }
        let draws: usize = self.objects.iter().map(|o| o.materials.len().max(1) + o.empty_slots as usize).sum();
        if self.objects.len() > 1 || draws > 1 {
            lines.push(format!("{draws} draw(s): one for each material of each object."));
        }
        lines.extend(self.holds.told());
        lines.extend(self.densities());
        for o in &self.objects {
            let mut faults = Vec::new();
            for (count, what) in [
                (o.open_edges, "open edges (holes)"),
                (o.bad_edges, "edges where more than two faces meet"),
                (o.loose_vertices, "loose vertices"),
                (o.flat_faces, "faces without area"),
                (o.inward_faces, "faces pointing inward"),
                (o.uv_outside, "faces with UVs outside 0-1"),
            ] {
                if count > 0 {
                    faults.push(format!("{count} {what}"));
                }
            }
            if !o.uv {
                faults.push("no UVs".into());
            }
            if o.transformed() {
                faults.push("scale or rotation not applied".into());
            }
            if o.uv_mirrored > 0 {
                faults.push(format!(
                    "{} faces with a mirrored unwrap (a normal map reads turned over there)",
                    o.uv_mirrored
                ));
            }
            if o.empty_slots > 0 {
                faults.push(format!("{} material slot(s) with no material", o.empty_slots));
            }
            if let Some(skin) = &o.skin {
                if skin.unweighted > 0 {
                    faults.push(format!("{} vertices no bone moves", skin.unweighted));
                }
                if skin.over_four > 0 {
                    faults.push(format!("{} vertices more than four bones move", skin.over_four));
                }
            }
            // (Said for a good unwrap too: a model that checked it itself with a Blender operator saw every face of a
            // good one overlap, and refused the bake.)
            let unwrap = match o.uv_overlap {
                Some(shared) if o.uv && shared < 0.005 => "; UVs inside 0-1, not overlapping".into(),
                Some(shared) if o.uv => format!("; UVs overlap on {:.0}% of what they cover", shared * 100.0),
                None if o.uv && o.uv_outside == 0 => "; UV overlap not measured".into(),
                _ => String::new(),
            };
            let origin = match o.origin {
                Some(at) if at.iter().all(|d| d.abs() <= 0.001) => "; origin at the centre of its bottom".into(),
                Some([x, y, z]) => {
                    format!("; origin {} x {} x {} mm from the centre of its bottom (X, Y, Z)", mm(x), mm(y), mm(z))
                }
                None => String::new(),
            };
            let mut more = String::new();
            if let (Some(islands), Some(used)) = (o.uv_islands, o.uv_used) {
                more.push_str(&format!("; {islands} UV island(s) on {:.0}% of the square", used * 100.0));
            }
            if let Some(density) = o.density(o.texture_side()) {
                more.push_str(&format!("; {density:.0} px/m at {} px", o.texture_side()));
            }
            if let Some(skin) = &o.skin {
                more.push_str(&format!("; bent by {} ({} bones)", skin.skeleton, skin.bones));
            }
            if o.shape_keys > 0 {
                more.push_str(&format!("; {} shape key(s)", o.shape_keys));
            }
            if !o.modifiers.is_empty() {
                more.push_str(&format!("; modifiers not applied: {}", o.modifiers.join(", ").to_lowercase()));
            }
            if let Some(volume) = o.volume.filter(|v| *v > 0.0) {
                more.push_str(&format!("; holds {:.1} cm3", volume * 1e6));
            }
            let origin = format!("{origin}{more}");
            lines.push(format!(
                "- {}: {} x {} x {} mm, {} triangles{}{}; {}{unwrap}{origin}",
                o.name,
                mm(o.size[0]),
                mm(o.size[1]),
                mm(o.size[2]),
                o.triangles,
                if o.ngons > 0 { format!(", {} n-gons", o.ngons) } else { String::new() },
                if o.materials.is_empty() { String::new() } else { format!(", materials {}", o.materials.join(", ")) },
                if faults.is_empty() { "a clean closed surface".into() } else { faults.join("; ") }
            ));
        }
        if let Some(shared) = self.uv_together.filter(|shared| *shared >= 0.005) {
            lines.push(format!(
                "The UVs of its objects lie over each other on {:.0}% of what they cover: maps baked into one picture \
                 for all of them would be written over.",
                shared * 100.0
            ));
        }
        lines.join("\n")
    }
}

impl Facts {
    /// How unlike the objects are in texels a metre, when it is more than by half: side by side, one is sharp and
    /// the other blurred. Each at the same texture size, so that it is the unwraps that are compared.
    fn densities(&self) -> Option<String> {
        let each: Vec<(&str, f64)> =
            self.objects.iter().filter_map(|o| Some((o.name.as_str(), o.density(2048)?))).collect();
        let least = each.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1))?;
        let most = each.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
        (most.1 > least.1 * 1.5).then(|| {
            format!(
                "Texel density differs {:.1} times between its objects at one texture size: {} {:.0} px/m, {} {:.0} px/m at 2048 px.",
                most.1 / least.1,
                least.0,
                least.1,
                most.0,
                most.1
            )
        })
    }
}

impl Holds {
    /// What is worth a line: none for a file that is its meshes alone.
    fn told(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let kinds = |of: &std::collections::BTreeMap<String, u64>| {
            of.iter().map(|(kind, n)| format!("{n} {kind}")).collect::<Vec<_>>().join(", ")
        };
        if !self.cameras.is_empty() || !self.lights.is_empty() {
            let camera = match (&self.camera, self.cameras.len()) {
                (_, 0) => "no camera".to_string(),
                (Some(active), 1) => format!("camera {active}"),
                (Some(active), n) => format!("{n} cameras, rendered from {active}"),
                (None, n) => format!("{n} camera(s), none chosen to render from"),
            };
            let lights =
                if self.lights.is_empty() { "no lights".into() } else { format!("lights: {}", kinds(&self.lights)) };
            lines.push(format!("Scene: {camera}; {lights}."));
        }
        if !self.skeletons.is_empty() {
            let each: Vec<String> = self.skeletons.iter().map(|s| format!("{} ({} bones)", s.name, s.bones)).collect();
            lines.push(format!("Skeleton(s): {}.", each.join(", ")));
        }
        if !self.animations.is_empty() {
            let each: Vec<String> =
                self.animations.iter().take(20).map(|a| format!("{} {:.1} s", a.name, a.seconds)).collect();
            lines.push(format!("{} animation(s): {}.", self.animations.len(), each.join(", ")));
        }
        if !self.others.is_empty() {
            lines.push(format!("Not meshes, and in none of the counts: {}.", kinds(&self.others)));
        }
        if self.instances > 0 {
            lines.push(format!(
                "{} copies made by an instancer (geometry nodes, a collection placed again) draw {} triangles more: they are in none of the counts.",
                self.instances, self.instanced_triangles
            ));
        }
        if self.hidden_meshes > 0 {
            lines.push(format!("{} mesh object(s) hidden from a render are not measured.", self.hidden_meshes));
        }
        if !self.missing_libraries.is_empty() {
            lines.push(format!("Takes parts from files that are not there: {}.", self.missing_libraries.join(", ")));
        }
        lines
    }
}
