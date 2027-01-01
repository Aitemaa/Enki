//! Drives the built binary the way an MCP client does.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use enki_codec::{
    EncodePixels, ExportFormat, ExportOptions, SourcePixels, decode_image, encode_image,
    generate_demo_image,
};
use serde_json::{Value, json};

static DIRS: AtomicUsize = AtomicUsize::new(0);

struct Client {
    dir: PathBuf,
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next_id: u64,
}

fn enki(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_enki"));
    for name in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "APPDATA"] {
        c.env(name, dir.join("home"));
    }
    c
}

impl Client {
    fn start() -> Self {
        let n = DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("enki-agent-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let demo = generate_demo_image(360, 240);
        let SourcePixels::Rgb8(rgb) = demo.pixels else {
            panic!("demo is 8-bit");
        };
        let options = ExportOptions {
            format: ExportFormat::Png,
            ..Default::default()
        };
        let photo = dir.join("photo.png");
        encode_image(&photo, 360, 240, EncodePixels::Rgb8(&rgb), &options, &[]).unwrap();
        let mut child = enki(&dir)
            .arg("--mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            dir,
            next_id: 0,
        }
    }

    fn photo(&self) -> String {
        self.dir.join("photo.png").to_string_lossy().into_owned()
    }

    fn send(&mut self, line: &str) {
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string(),
        );
        let reply = self.read();
        assert_eq!(reply["id"], id);
        reply
    }

    fn raw(&mut self, tool: &str, args: Value) -> Value {
        let reply = self.request("tools/call", json!({"name": tool, "arguments": args}));
        reply["result"].clone()
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let result = self.raw(tool, args);
        assert_eq!(result["isError"], false, "{result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn refuse(&mut self, tool: &str, args: Value) -> String {
        let result = self.raw(tool, args);
        assert_eq!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.input.take();
        let exit = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
        if !std::thread::panicking() {
            assert!(exit.unwrap().success());
        }
    }
}

#[test]
fn clients_with_a_handshake_are_served() {
    let mut c = Client::start();
    let hello = c.request("initialize", json!({"protocolVersion": "2025-06-18"}));
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    let list = c.request("tools/list", json!({}));
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 6);
    assert!(list["result"].get("resultType").is_none());
    let newer = c.request("initialize", json!({"protocolVersion": "2099-01-01"}));
    assert_eq!(newer["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(c.request("ping", json!({}))["result"], json!({}));
}

#[test]
fn clients_without_a_handshake_are_served() {
    let mut c = Client::start();
    let meta = |version: &str| {
        json!({"_meta": {
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
        }})
    };
    let found = c.request("server/discover", meta("2026-07-28"))["result"].clone();
    assert_eq!(found["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(found["resultType"], "complete");
    let list = c.request("tools/list", meta("2026-07-28"))["result"].clone();
    assert!(list["ttlMs"].is_u64() && list["cacheScope"] == "public");
    let old = c.request("tools/list", meta("1900-01-01"))["error"].clone();
    assert_eq!(old["code"], -32022);
    assert_eq!(old["data"]["supported"], json!(["2026-07-28"]));
    let bare = json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}});
    assert_eq!(c.request("tools/list", bare)["error"]["code"], -32602);
}

#[test]
fn broken_messages_get_an_error_and_the_server_keeps_going() {
    let mut c = Client::start();
    c.send("{nope");
    assert_eq!(c.read()["error"]["code"], -32700);
    c.send("[]");
    assert_eq!(c.read()["error"]["code"], -32600);
    assert_eq!(c.request("tools/fly", json!({}))["error"]["code"], -32601);
    let unknown = c.request("tools/call", json!({"name": "fly"}));
    assert_eq!(unknown["error"]["code"], -32602);
    assert!(
        c.refuse("view_photo", json!({"path": "/nope.jpg"}))
            .contains("/nope.jpg")
    );
}

#[test]
fn an_edit_shows_saves_and_builds_on_itself() {
    let mut c = Client::start();
    let photo = c.photo();
    let before = std::fs::read(&photo).unwrap();
    let plain = c.raw("view_photo", json!({"path": photo}));
    assert_eq!(plain["content"][1]["mimeType"], "image/jpeg");
    let dark = c.call("view_photo", json!({"path": photo}));
    let up = json!({"path": photo, "changes": {"light": {"exposure": 1.5}}});
    let bright = c.call("edit_photo", up);
    let median = |v: &Value| v["tones"]["median"].as_u64().unwrap();
    assert!(median(&bright) > median(&dark) + 20, "{dark} {bright}");
    c.call(
        "edit_photo",
        json!({"path": photo, "changes": {"color": {"temp": 10}}}),
    );
    let now = c.call("view_photo", json!({"path": photo}));
    assert_eq!(
        now["edits"],
        json!({"light": {"exposure": 1.5}, "color": {"temp": 10.0}})
    );
    assert_eq!(now["versions"], json!(["Agent edit"]));
    assert_eq!(std::fs::read(&photo).unwrap(), before);
}

#[test]
fn a_preview_saves_nothing() {
    let mut c = Client::start();
    let photo = c.photo();
    let args = json!({"path": photo, "save": false, "preset": "Editorial Warm"});
    let tried = c.call("edit_photo", args);
    assert_eq!(tried["saved"], false);
    assert!(tried["edits"]["light"].is_object());
    let now = c.call("view_photo", json!({"path": photo}));
    assert_eq!(now["edits"], json!({}));
}

#[test]
fn edits_made_by_hand_can_be_restored() {
    let mut c = Client::start();
    let photo = c.photo();
    let hand = c.dir.join("photo.png.enki.json");
    std::fs::write(&hand, r#"{"light": {"contrast": 33.0}, "rating": 4}"#).unwrap();
    for exposure in [1.0, 2.0] {
        let changes = json!({"light": {"exposure": exposure}});
        c.call(
            "edit_photo",
            json!({"path": photo, "start_from": "original", "changes": changes}),
        );
        let past = std::time::SystemTime::UNIX_EPOCH;
        let old = std::fs::File::options().write(true).open(&hand).unwrap();
        old.set_modified(past).unwrap();
    }
    let now = c.call("view_photo", json!({"path": photo}));
    assert_eq!(now["versions"], json!(["Before agent edit", "Agent edit"]));
    assert_eq!(now["rating"], 4);
    let args = json!({"path": photo, "start_from": "Before agent edit"});
    let back = c.call("edit_photo", args);
    assert_eq!(back["edits"], json!({"light": {"contrast": 33.0}}));
    let missing = c.refuse("edit_photo", json!({"path": photo, "start_from": "Nope"}));
    assert!(missing.contains("Before agent edit"));
}

#[test]
fn a_mask_lands_where_the_agent_points_in_a_cropped_photo() {
    let mut c = Client::start();
    let photo = c.photo();
    let crop = json!({"geometry": {"crop": [0.5, 0.5, 0.5, 0.5]}});
    c.call("edit_photo", json!({"path": photo, "changes": crop}));
    let corner = json!({"path": photo, "region": [0.0, 0.0, 0.3, 0.3]});
    let other = json!({"path": photo, "region": [0.7, 0.7, 0.3, 0.3]});
    let picture = |c: &mut Client, args: &Value| {
        c.raw("view_photo", args.clone())["content"][1]["data"].clone()
    };
    let (a, b) = (picture(&mut c, &corner), picture(&mut c, &other));
    let masks = json!({"masks": [{
        "name": "Corner",
        "components": [{"shape": {"type": "radial", "center": [0.1, 0.1], "radius": [0.2, 0.2]}}],
        "sliders": {"exposure": 2},
    }]});
    let edited = c.call("edit_photo", json!({"path": photo, "changes": masks}));
    let shape = &edited["edits"]["masks"][0]["components"][0]["shape"];
    assert!(
        (shape["center"][0].as_f64().unwrap() - 0.1).abs() < 1e-3,
        "{shape}"
    );
    assert_ne!(picture(&mut c, &corner), a);
    assert_eq!(picture(&mut c, &other), b);
}

#[test]
fn a_preset_is_saved_found_applied_and_not_replaced_by_accident() {
    let mut c = Client::start();
    let photo = c.photo();
    let look = json!({"name": "Dusk", "changes": {"color": {"temp": -15}}, "include": ["color"]});
    c.call("save_preset", look.clone());
    assert!(c.refuse("save_preset", look.clone()).contains("overwrite"));
    let mut again = look;
    again["overwrite"] = true.into();
    c.call("save_preset", again);
    let built_in = json!({"name": "Editorial Warm", "changes": {"color": {"temp": 5}}});
    assert!(c.refuse("save_preset", built_in).contains("built-in"));
    let info = c.call("list_presets", json!({"name": "dusk"}));
    assert_eq!(info["changes"], json!({"color": {"temp": -15.0}}));
    assert_eq!(info["include"], json!(["color"]));
    let light = json!({"light": {"exposure": 1}});
    c.call("edit_photo", json!({"path": photo, "changes": light}));
    let done = c.call("edit_photo", json!({"path": photo, "preset": "Dusk"}));
    assert_eq!(
        done["edits"],
        json!({"light": {"exposure": 1.0}, "color": {"temp": -15.0}})
    );
}

#[test]
fn exports_never_replace_files_by_accident() {
    let mut c = Client::start();
    let photo = c.photo();
    let out = c.dir.join("out.jpg");
    let args = json!({"path": photo, "output": out.to_string_lossy(), "long_edge": 120});
    c.call("export_photo", args.clone());
    assert_eq!(decode_image(&out).unwrap().metadata.width, 120);
    assert!(c.refuse("export_photo", args).contains("overwrite"));
    let same = json!({"path": photo, "output": photo, "overwrite": true});
    assert!(c.refuse("export_photo", same).contains("original"));
}

#[test]
fn one_tool_runs_from_the_command_line() {
    let c = Client::start();
    let shot = c.dir.join("shot.jpg");
    let args = json!({"path": c.photo(), "size": 256}).to_string();
    let run = enki(&c.dir)
        .args(["--tool", "view_photo", &args, "-o"])
        .arg(&shot)
        .output()
        .unwrap();
    assert!(run.status.success());
    let data: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(data["width"], 360);
    assert_eq!(decode_image(&shot).unwrap().metadata.width, 256);
    let wrong = enki(&c.dir)
        .args(["--tool", "view_photo", "{}"])
        .output()
        .unwrap();
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("path is required"));
}
