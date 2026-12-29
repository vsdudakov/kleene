//! An artist's work, served to kleene's agent as MCP tools (`kleene art mcp`), by the program each part of it is
//! done with:
//!
//! - [`blender`]: models measured, shown, baked, rendered and converted by a Blender run without its window, and
//!   the Blender a person has open seen and worked in ([`blender::live`]);
//! - [`unity`], [`godot`]: a game engine's project read as files, and the engine run without its window;
//! - [`pictures`]: pixels measured and changed exactly, pictures generated or cut out, a video's frames;
//! - [`models`]: what is read of a model file without a program, and a project's rules for its assets;
//! - [`bridge`]: how kleene and its bridge inside an open program find and know each other;
//! - [`product`]: the two interfaces a program is known by, an engine's and an open editor's, each implemented
//!   in the program's own folder;
//! - [`tools`]: the tools themselves, as the agent is told of them; [`serve`]: the MCP server.
//!
//! The work a model does as well by a script, and checking it against what was asked, is left to the model.

pub mod blender;
pub mod bridge;
pub mod godot;
pub mod models;
pub mod pictures;
pub mod product;
pub mod serve;
pub mod tools;
pub mod unity;

/// Makes every bridge that is installed this kleene's own: the add-on of the person's Blenders, and the Godot
/// plugin and the Unity package of the project at `project`, where they are an older kleene's (a later one is
/// left). Installs none. A line for each one changed, with what the person does for it to be the one that answers.
pub fn refresh_bridges(project: &std::path::Path) -> Vec<String> {
    let renewed = |editor: &&dyn product::Editor| {
        let folder = editor.refresh(project)?;
        Some(format!("kleene's bridge in {} is this version's now ({folder}): {}.", editor.title(), editor.link().then))
    };
    product::editors().iter().filter_map(renewed).collect()
}
