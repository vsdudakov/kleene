//! An artist's work, served to kleene's agent as MCP tools (`kleene art mcp`): Blender run and its models
//! measured, shown, baked and rendered ([`blender`]); pictures generated or cut out ([`generate`]); Unity
//! projects read and run ([`unity`]). The work a model does as well by a script, on pictures, and checking it
//! against what was asked, is left to the model.

pub mod blender;
pub mod generate;
pub mod gltf;
pub mod godot;
pub mod live;
pub mod pixels;
pub mod rules;
pub mod serve;
pub mod texture;
pub mod tool;
pub mod tools;
pub mod unity;
pub mod video;
