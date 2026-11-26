pub mod agent_page;
pub mod claude;
pub mod codex;
pub mod doc;
pub mod grammars;
pub mod highlight;
pub mod html;
pub mod math;
pub mod opencode;
pub mod paths;
pub mod pi;
pub mod recent;
pub mod render;
pub mod replies;
pub mod settings;
pub mod spec;
pub mod transport;

pub const AGENT_INSTRUCTIONS: &str = "Put questions that need the user's answer under a `## Questions` heading as a numbered list; give suggested answers as nested `- ` items. Answers the user gives through limpid arrive complete; only pull the limpid page if they are unclear.";
