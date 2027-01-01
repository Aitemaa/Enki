//! Tools that let an agent view and edit photos, over MCP (`--mcp`) or one call at a time (`--tool`).

mod edits;
mod mcp;
mod schema;
mod tools;

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use serde_json::Value;

pub use mcp::serve;
use tools::Session;

/// Runs one tool and prints its JSON result, or lists every tool when `name` is `None`.
pub fn run_tool(
    name: Option<&str>,
    args: Option<&str>,
    preview: Option<&Path>,
) -> Result<(), String> {
    let Some(name) = name else {
        return print(&schema::tools());
    };
    let text = match args {
        Some("-") => {
            let mut s = String::new();
            std::io::stdin()
                .read_to_string(&mut s)
                .map_err(|e| format!("cannot read standard input: {e}"))?;
            s
        }
        Some(s) => s.to_string(),
        None => "{}".to_string(),
    };
    let args = serde_json::from_str(&text).map_err(|e| format!("the input is not JSON: {e}"))?;
    let reply = Session::default().call(name, &args)?;
    if let Some(path) = preview {
        let jpeg = reply
            .image
            .ok_or_else(|| format!("{name} does not return a picture"))?;
        fs::write(path, jpeg).map_err(|e| format!("cannot write '{}': {e}", path.display()))?;
    }
    print(&reply.data)
}

fn print(value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let _ = writeln!(std::io::stdout(), "{text}");
    Ok(())
}
