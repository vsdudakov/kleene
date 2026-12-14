//! An artist's work, served to kleene's agent as MCP tools (`kleene art mcp`): pictures looked at, measured and
//! changed ([`pixels`]); Blender run and its models measured, shown, baked and rendered ([`blender`]); pictures
//! generated or cut out ([`generate`]); Unity projects read and run ([`unity`]); and the brief a piece of work
//! is accepted on, measured by these tools and not by the model ([`brief`]).

pub mod blender;
pub mod brief;
pub mod generate;
pub mod gltf;
pub mod pixels;
pub mod serve;
pub mod tool;
pub mod tools;
pub mod unity;
pub mod video;
