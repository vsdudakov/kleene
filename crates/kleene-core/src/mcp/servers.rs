//! The MCP servers the person named in their settings files.

use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    /// The program of a server kleene starts and talks to over its streams.
    pub command: String,
    pub args: Vec<String>,
    /// Variables the program is started with, beside kleene's own.
    pub env: Vec<(String, String)>,
    /// The address of a server that is running already (MCP over HTTP), in place of a program.
    pub url: Option<String>,
    /// Headers sent with every request to `url`.
    pub headers: Vec<(String, String)>,
    /// How long one call may take, in seconds (`"timeout"`): a bake or a render takes minutes.
    pub timeout: Option<u64>,
    /// Its tools that send something to people (`"publishes": ["send_message"]`): as a push, the person's rule or
    /// yes alone lets one run.
    pub publishes: Vec<String>,
}

/// A value of the settings with `$NAME` or `${NAME}` taken from kleene's own
/// environment, so that a token is named in the file and never written in it.
fn from_environment(value: &str) -> String {
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)").expect("a name")
    });
    NAME.replace_all(value, |found: &regex::Captures<'_>| {
        let name = found.get(1).or_else(|| found.get(2)).map_or("", |m| m.as_str());
        std::env::var(name).unwrap_or_default()
    })
    .into_owned()
}

fn pairs(value: &Value) -> Vec<(String, String)> {
    let pairs = value.as_object().into_iter().flatten();
    pairs.filter_map(|(name, v)| Some((name.clone(), from_environment(v.as_str()?)))).collect()
}

/// The servers named in settings files, a program to start or an address to reach:
/// `{"mcp": {"<name>": {"command": "…", "args": […], "env": {…}}, "<name>": {"url": "https://…", "headers": {…}}}}`.
/// A server with `"off": true` is not connected (a project turning off one of the person's).
pub fn servers_in(files: &[PathBuf]) -> Vec<Server> {
    let mut out: Vec<Server> = Vec::new();
    for file in files {
        let Some(value) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let Some(servers) = value["mcp"].as_object() else { continue };
        for (name, s) in servers {
            out.retain(|o| &o.name != name);
            let url = s["url"].as_str().map(from_environment).filter(|u| !u.is_empty());
            let command = s["command"].as_str().unwrap_or_default();
            if s["off"] == true || (command.is_empty() && url.is_none()) {
                continue;
            }
            let args =
                s["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(from_environment).collect();
            out.push(Server {
                name: name.clone(),
                command: command.into(),
                args,
                env: pairs(&s["env"]),
                url,
                headers: pairs(&s["headers"]),
                timeout: s["timeout"].as_u64(),
                publishes: s["publishes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_come_from_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let (mine, project) = (tmp.path().join("mine.json"), tmp.path().join("project.json"));
        std::fs::write(
            &mine,
            r#"{"mcp": {
                "underdy": {"command": "underdy-server", "args": ["mcp"], "env": {"UNDERDY_MCP_URL": "http://127.0.0.1:3000", "HOME_IS": "$HOME"}},
                "tracker": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer ${KLEENE_NO_SUCH_TOKEN}"}},
                "sentry": {"command": "sentry-mcp"},
                "nothing": {}
            }}"#,
        )
        .unwrap();
        // The project turns one of the person's off.
        std::fs::write(&project, r#"{"mcp": {"sentry": {"off": true}}}"#).unwrap();
        let home = std::env::var("HOME").unwrap_or_default();
        assert_eq!(
            servers_in(&[mine, project]),
            vec![
                Server {
                    name: "tracker".into(),
                    url: Some("https://mcp.example.com/mcp".into()),
                    headers: vec![("Authorization".into(), "Bearer ".into())],
                    ..Server::default()
                },
                Server {
                    name: "underdy".into(),
                    command: "underdy-server".into(),
                    args: vec!["mcp".into()],
                    env: vec![("HOME_IS".into(), home), ("UNDERDY_MCP_URL".into(), "http://127.0.0.1:3000".into())],
                    ..Server::default()
                },
            ]
        );
    }
}
