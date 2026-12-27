//! A real stdio client exercises editor buffers through the public executable.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Project(PathBuf);
impl Project {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "oxid-lsp-雪 {}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn uri(&self, name: &str) -> String {
        uri(&self.0.join(name))
    }
    fn package(&self, prefix: &str, name: &str, extra: &str, source: &str) {
        self.write(
            &format!("{prefix}oxid.toml"),
            &format!("[project]\nname=\"{name}\"\nedition=\"typed-preview\"\n{extra}"),
        );
        self.write(&format!("{prefix}src/main.ox"), source);
    }
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command
            .current_dir(&self.0)
            .env_remove("OXID_PATH")
            .env("OXID_LLVM_BIN", self.0.join("no-llvm-tools"))
            .env("OXID_CACHE_DIR", self.0.join("download-cache"));
        command
    }
    fn unchanged(&self) {
        for path in [".oxid", "oxid.lock", "download-cache"] {
            assert!(
                !self.0.join(path).exists(),
                "unexpected editor output {path}"
            );
        }
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("retained LSP fixture: {}", self.0.display());
        } else {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}

fn uri(path: &Path) -> String {
    let path = path.to_str().unwrap().replace('\\', "/");
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    let mut result = if path.starts_with('/') {
        "file://"
    } else {
        "file:///"
    }
    .to_owned();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte) {
            result.push(char::from(byte));
        } else {
            result.push_str(&format!("%{byte:02X}"));
        }
    }
    result
}

struct Client {
    child: Child,
    input: ChildStdin,
    output: mpsc::Receiver<Result<Value, String>>,
    diagnostics: BTreeMap<String, Value>,
    messages: Vec<Value>,
    next: u64,
}
impl Client {
    fn spawn(project: &Project, explicit: bool) -> Self {
        let mut command = project.command();
        command.args(["lsp", "--stdio"]);
        if explicit {
            command.args(["--edition", "typed-preview"]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let message = (|| -> Result<Option<Value>, String> {
                    let mut line = String::new();
                    if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                        return Ok(None);
                    }
                    let count: usize = line
                        .strip_prefix("Content-Length: ")
                        .and_then(|s| s.trim().parse().ok())
                        .filter(|n| *n <= 32 * 1024 * 1024)
                        .ok_or_else(|| format!("invalid server header {line:?}"))?;
                    line.clear();
                    reader.read_line(&mut line).map_err(|e| e.to_string())?;
                    if line != "\r\n" {
                        return Err(format!("invalid server separator {line:?}"));
                    }
                    let mut body = vec![0; count];
                    reader.read_exact(&mut body).map_err(|e| e.to_string())?;
                    serde_json::from_slice(&body)
                        .map(Some)
                        .map_err(|e| e.to_string())
                })();
                match message {
                    Ok(Some(value)) => {
                        if sender.send(Ok(value)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        break;
                    }
                }
            }
        });
        Self {
            child,
            input,
            output,
            diagnostics: BTreeMap::new(),
            messages: Vec::new(),
            next: 0,
        }
    }
    fn raw(&mut self, body: &[u8]) {
        write!(self.input, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
        // Splitting the body checks that the server consumes a stream, not lines.
        for chunk in body.chunks(7) {
            self.input.write_all(chunk).unwrap();
        }
        self.input.flush().unwrap();
    }
    fn send(&mut self, value: Value) {
        self.raw(&serde_json::to_vec(&value).unwrap());
    }
    fn receive(&mut self) -> Value {
        self.output
            .recv_timeout(Duration::from_secs(30))
            .expect("language server response timeout")
            .expect("invalid language server response")
    }
    fn request_id(&mut self, id: Value, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        loop {
            let response = self.receive();
            if response.get("id") == Some(&id) {
                return response;
            }
            self.record(response);
        }
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        self.request_id(self.next.into(), method, params)
    }
    fn record(&mut self, message: Value) {
        if message["method"] == "textDocument/publishDiagnostics" {
            self.diagnostics.insert(
                message["params"]["uri"].as_str().unwrap().into(),
                message["params"].clone(),
            );
        }
        self.messages.push(message);
    }
    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}));
    }
    fn barrier(&mut self) {
        let response = self.request("oxid/testBarrier", Value::Null);
        assert_eq!(response["error"]["code"], -32601);
    }
    fn initialize(&mut self, project: &Project) {
        let response = self.request(
            "initialize",
            json!({"rootUri":project.uri(""),"capabilities":{}}),
        );
        assert_eq!(
            response["result"]["capabilities"]["positionEncoding"], "utf-16",
            "{response}"
        );
        assert_eq!(
            response["result"]["capabilities"]["textDocumentSync"]["change"],
            2
        );
        assert_eq!(response["result"]["capabilities"]["hoverProvider"], true);
        assert_eq!(
            response["result"]["capabilities"]["referencesProvider"],
            true
        );
    }
    fn open(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument":{"uri":uri,"languageId":"oxid","version":1,"text":text}}),
        );
        self.barrier();
    }
    fn change(&mut self, uri: &str, version: i32, changes: Value) {
        self.notify(
            "textDocument/didChange",
            json!({"textDocument":{"uri":uri,"version":version},"contentChanges":changes}),
        );
        self.barrier();
    }
    fn clean(&self, uri: &str) {
        let report = self
            .diagnostics
            .get(uri)
            .expect("missing diagnostic publication");
        assert_eq!(report["diagnostics"], json!([]), "{report}");
    }
    fn finish(mut self) {
        assert_eq!(self.request("shutdown", Value::Null)["result"], Value::Null);
        self.notify("exit", Value::Null);
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "server did not exit"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut stderr = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert!(stderr.is_empty(), "{stderr}");
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn stdio_lifecycle_exact_request_ids_and_malformed_json_recovery() {
    let p = Project::new();
    let mut c = Client::spawn(&p, true);
    assert_eq!(
        c.request("textDocument/formatting", json!({}))["error"]["code"],
        -32002
    );
    c.raw(br#"{"jsonrpc":"2.0","id":1,"id":2,"method":"initialize"}"#);
    assert_eq!(c.receive()["error"]["code"], -32700);
    c.initialize(&p);
    for id in [json!(9_223_372_036_854_775_807i64), json!("雪🦀")] {
        let response = c.request_id(id.clone(), "unknown/request", json!({}));
        assert_eq!(response["id"], id);
        assert_eq!(response["error"]["code"], -32601);
    }
    assert_eq!(c.request("initialize", json!({}))["error"]["code"], -32600);
    c.finish();
    p.unchanged();
}

#[test]
fn utf16_incremental_edits_versioning_resync_and_formatting_preserve_disk() {
    let p = Project::new();
    let saved = "fn main()->i32{return 1/0;}\n";
    p.write("main.ox", saved);
    let uri = p.uri("main.ox");
    let text = "fn main()->i32{let c='🦀';return missing;}\r\n";
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&uri, text);
    let start = text[..text.find("missing").unwrap()].encode_utf16().count();
    let report = &c.diagnostics[&uri];
    assert_eq!(report["version"], 1);
    assert!(
        report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["range"]["start"] == json!({"line":0,"character":start})),
        "{report}"
    );
    c.change(&uri, 2, json!([{"range":{"start":{"line":0,"character":start},"end":{"line":0,"character":start+7}},"rangeLength":7,"text":"42"}]));
    c.clean(&uri);
    assert_eq!(c.diagnostics[&uri]["version"], 2);
    c.change(&uri, 1, json!([{"text":"bad stale source"}]));
    c.clean(&uri);
    assert_eq!(c.diagnostics[&uri]["version"], 2);
    let response = c.request(
        "textDocument/formatting",
        json!({"textDocument":{"uri":uri},"options":{"tabSize":4,"insertSpaces":true}}),
    );
    let edits = response["result"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["range"]["end"], json!({"line":1,"character":0}));
    let formatted = edits[0]["newText"].as_str().unwrap();
    assert!(formatted.contains("return 42;"));
    assert!(formatted.contains("🦀"));
    c.change(&uri, 3, json!([{"text":formatted}]));
    c.clean(&uri);
    assert_eq!(
        c.request(
            "textDocument/formatting",
            json!({"textDocument":{"uri":uri}})
        )["result"],
        json!([])
    );
    c.change(&uri, 4, json!([{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":0}},"text":""}]));
    assert_eq!(
        c.request(
            "textDocument/formatting",
            json!({"textDocument":{"uri":uri}})
        )["error"]["code"],
        -32803
    );
    c.change(&uri, 5, json!([{"text":saved}]));
    c.clean(&uri);
    c.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}));
    c.barrier();
    c.clean(&uri);
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), saved);
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn project_modules_and_declared_tests_use_unsaved_buffers_without_execution() {
    let p = Project::new();
    p.package(
        "",
        "app",
        "[tests]\nsmoke=\"tests/smoke.ox\"\n",
        "mod helper;fn main()->i32{return crate::helper::answer()+1/0;}",
    );
    let bad = "pub fn answer()->i32{return missing;}";
    p.write("src/helper.ox", bad);
    p.write("tests/smoke.ox", "fn main()->i32{return missing;}");
    let helper = p.uri("src/helper.ox");
    let test = p.uri("tests/smoke.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&helper, "pub fn answer()->i32{return 42;}");
    c.clean(&helper);
    assert!(!c.diagnostics[&test]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.open(&test, "fn main()->i32{return 1/0;}");
    c.clean(&test);
    c.clean(&helper);
    c.change(&helper, 2, json!([{"text":bad}]));
    assert!(!c.diagnostics[&helper]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.change(
        &helper,
        3,
        json!([{"text":"pub fn answer()->i32{return 42;}"}]),
    );
    c.clean(&helper);
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("src/helper.ox")).unwrap(), bad);
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn dependency_buffer_changes_update_importing_project_and_preserve_lock() {
    let p = Project::new();
    p.package(
        "",
        "application",
        "[dependencies]\nmath=\"math\"\n",
        "use crate::math::answer;fn main()->i32{return answer();}",
    );
    p.write(
        "math/oxid.toml",
        "[project]\nname=\"math\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
    );
    let bad = "pub fn answer()->bool{return true;}";
    p.write("math/src/lib.ox", bad);
    let lock = p.command().arg("lock").output().unwrap();
    assert!(lock.status.success(), "{lock:?}");
    let lock = fs::read(p.0.join("oxid.lock")).unwrap();
    let app = p.uri("src/main.ox");
    let library = p.uri("math/src/lib.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(
        &app,
        "use crate::math::answer;fn main()->i32{return answer();}",
    );
    assert!(!c.diagnostics[&app]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.open(&library, "pub fn answer()->i32{return 42;}");
    c.clean(&app);
    c.clean(&library);
    c.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":library}}),
    );
    c.barrier();
    assert!(!c.diagnostics[&app]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.finish();
    assert_eq!(fs::read(p.0.join("oxid.lock")).unwrap(), lock);
    assert_eq!(
        fs::read_to_string(p.0.join("math/src/lib.ox")).unwrap(),
        bad
    );
    assert!(!p.0.join(".oxid").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn workspace_checks_every_member_including_unselected_members() {
    let p = Project::new();
    p.write("oxid.toml", "[workspace]\nedition=\"typed-preview\"\nmembers=[\"one\",\"two\"]\ndefault-members=[\"one\"]\n");
    p.package("one/", "one", "", "fn main()->i32{return 1/0;}");
    p.package("two/", "two", "", "fn main()->i32{return missing;}");
    let one = p.uri("one/src/main.ox");
    let two = p.uri("two/src/main.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&one, "fn main()->i32{return 1/0;}");
    assert!(!c.diagnostics[&two]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.open(&two, "fn main()->i32{return 2;}");
    c.clean(&one);
    c.clean(&two);
    c.finish();
    p.unchanged();
}

#[test]
fn explicit_edition_boundary_is_visible() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 42;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, "fn main()->i32{return 42;}");
    assert!(c.diagnostics[&path]["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("typed"));
    assert_eq!(
        c.request(
            "textDocument/formatting",
            json!({"textDocument":{"uri":path}})
        )["error"]["code"],
        -32803
    );
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn watched_disk_changes_and_unlinked_files_do_not_report_stale_success() {
    let p = Project::new();
    p.package(
        "",
        "application",
        "entry=\"./src/main.ox\"\n",
        "mod helper;fn main()->i32{return crate::helper::answer();}",
    );
    p.write("src/helper.ox", "pub fn answer()->i32{return 42;}");
    p.write("unused.ox", "fn main()->i32{return 0;}");
    let main = p.uri("src/main.ox");
    let helper = p.uri("src/helper.ox");
    let unused = p.uri("unused.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(
        &main,
        "mod helper;fn main()->i32{return crate::helper::answer();}",
    );
    c.clean(&main);
    p.write("src/helper.ox", "pub fn answer()->i32{return missing;}");
    c.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":helper,"type":2}]}),
    );
    c.barrier();
    assert!(!c.diagnostics[&helper]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    p.write("src/helper.ox", "pub fn answer()->i32{return 42;}");
    c.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":helper,"type":2}]}),
    );
    c.barrier();
    c.clean(&helper);
    c.open(&unused, "fn main()->i32{return 0;}");
    assert!(c.diagnostics[&unused]["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("not part of a checked project entry"));
    c.finish();
    p.unchanged();
}

#[test]
fn invalid_versions_and_oversized_updates_clear_results_until_full_resync() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 42;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, "fn main()->i32{return missing;}");
    assert!(!c.diagnostics[&path]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.notify("textDocument/didChange", json!({"textDocument":{"uri":path,"version":"invalid"},"contentChanges":[{"text":"fn main()->i32{return 42;}"}]}));
    c.barrier();
    c.clean(&path);
    assert_eq!(
        c.request(
            "textDocument/formatting",
            json!({"textDocument":{"uri":path}})
        )["error"]["code"],
        -32803
    );
    c.change(&path, 2, json!([{"text":"fn main()->i32{return 42;}"}]));
    c.clean(&path);
    c.change(&path, 3, json!([{"text":"x".repeat(1_048_577)}]));
    c.clean(&path);
    assert_eq!(
        c.request(
            "textDocument/formatting",
            json!({"textDocument":{"uri":path}})
        )["error"]["code"],
        -32803
    );
    c.notify(
        "textDocument/didSave",
        json!({"textDocument":{"uri":path},"text":"fn main()->i32{return 42;}"}),
    );
    c.barrier();
    c.clean(&path);
    assert!(c
        .request(
            "textDocument/formatting",
            json!({"textDocument":{"uri":path}})
        )
        .get("result")
        .is_some());
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn workspace_folder_changes_replace_closed_project_reports() {
    let p = Project::new();
    p.package("one/", "one", "", "fn main()->i32{return missing;}");
    p.package("two/", "two", "", "fn main()->i32{return other_missing;}");
    let mut c = Client::spawn(&p, false);
    let response = c.request(
        "initialize",
        json!({"workspaceFolders":[{"uri":p.uri("one"),"name":"one"}],"capabilities":{}}),
    );
    assert!(response.get("result").is_some(), "{response}");
    c.notify("initialized", json!({}));
    c.barrier();
    let one = p.uri("one/src/main.ox");
    let two = p.uri("two/src/main.ox");
    assert!(!c.diagnostics[&one]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.notify("workspace/didChangeWorkspaceFolders", json!({"event":{"removed":[{"uri":p.uri("one"),"name":"one"}],"added":[{"uri":p.uri("two"),"name":"two"}]}}));
    c.barrier();
    c.clean(&one);
    assert!(!c.diagnostics[&two]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.finish();
    p.unchanged();
}

#[test]
fn malformed_frame_rejects_before_source_access() {
    let p = Project::new();
    let mut child = p
        .command()
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Content-Length: 8388609\r\n\r\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(74));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("frame exceeds byte limit"));
    p.unchanged();
}

fn position_at(text: &str, needle: &str) -> Value {
    let prefix = &text[..text.find(needle).unwrap()];
    json!({"line":prefix.bytes().filter(|byte|*byte==b'\n').count(),"character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()})
}

#[test]
fn function_references_use_import_identity_and_unsaved_utf16_positions() {
    let project = Project::new();
    let saved = "mod alpha;\nmod beta;\nuse crate::alpha::value as named;\nfn main()->i32{return named() + crate::beta::value();}";
    let edited = "mod alpha;\nmod beta;\nuse crate::alpha::value as named;\nuse std::time::monotonic_millis;\nfn main()->i32{let note='🦀';let now=monotonic_millis();return named() + crate::beta::value() + crate::alpha::value();}";
    let child = "pub fn value()->i32{return 1;}";
    project.package("", "references", "", saved);
    project.write("src/alpha.ox", child);
    project.write("src/beta.ox", child);
    let main = project.uri("src/main.ox");
    let alpha = project.uri("src/alpha.ox");
    let mut client = Client::spawn(&project, false);
    client.initialize(&project);
    client.open(&main, saved);
    client.open(&alpha, child);
    client.change(&main, 2, json!([{"text":edited}]));
    for (uri, position, include_declaration, expected_count) in [
        (&main, position_at(edited, "named;"), false, 3),
        (&main, position_at(edited, "named()"), true, 4),
        (&alpha, position_at(child, "value()"), true, 4),
    ] {
        let result = client.request(
            "textDocument/references",
            json!({"textDocument":{"uri":uri},
            "position":position,"context":{"includeDeclaration":include_declaration}}),
        );
        let locations = result["result"]
            .as_array()
            .unwrap_or_else(|| panic!("{result}"));
        assert_eq!(locations.len(), expected_count, "{result}");
        for (needle, width) in [("value as named", 5), ("named()", 5), ("value();}", 5)] {
            let start = position_at(edited, needle);
            let mut end = start.clone();
            end["character"] = json!(start["character"].as_u64().unwrap() + width);
            assert!(
                locations.contains(&json!({"uri":main,"range":{"start":start,"end":end}})),
                "{needle}: {result}"
            );
        }
        assert_eq!(
            locations.iter().any(|location| location["uri"] == alpha),
            include_declaration
        );
    }
    client.finish();
    assert_eq!(
        fs::read_to_string(project.0.join("src/main.ox")).unwrap(),
        saved
    );
    project.unchanged();
}

fn check_references(
    client: &mut Client,
    uri: &str,
    text: &str,
    selection: &str,
    include: bool,
    expected: &[(&str, &str, &str, usize)],
) {
    let result = client.request(
        "textDocument/references",
        json!({"textDocument":{"uri":uri}, "position":position_at(text,selection),
               "context":{"includeDeclaration":include}}),
    );
    let locations = result["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{selection}: {result}"));
    assert_eq!(locations.len(), expected.len(), "{selection}: {result}");
    for &(uri, text, needle, width) in expected {
        let start = position_at(text, needle);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width as u64);
        assert!(
            locations.contains(&json!({"uri":uri,"range":{"start":start,"end":end}})),
            "{needle}: {result}"
        );
    }
}

#[test]
fn variant_references_follow_generic_declarations_and_ignore_unrelated_names() {
    let project = Project::new();
    let text = r#"enum Other { Some }
enum Choice<T> { None, Some(T) }
fn flag()->Choice<bool>{return Choice::<bool>::Some(true);}
fn main()->i32{let other=Other::Some;let chosen=Choice::<i32>::Some(42);
    match chosen{Choice::Some(number)=>{return number;},Choice::None=>{return 0;},}}"#;
    project.write("main.ox", text);
    let uri = project.uri("main.ox");
    let mut client = Client::spawn(&project, true);
    client.initialize(&project);
    client.open(&uri, text);
    client.clean(&uri);
    let expected = ["Some(true)", "Some(42)", "Some(number)", "Some(T)"]
        .map(|needle| (uri.as_str(), text, needle, 4));
    for needle in ["Some(T)", "Some(42)", "Some(number)"] {
        check_references(&mut client, &uri, text, needle, false, &expected[..3]);
    }
    check_references(&mut client, &uri, text, "Some(true)", true, &expected);
    check_references(
        &mut client,
        &uri,
        text,
        "Some;",
        false,
        &[(&uri, text, "Some;", 4)],
    );
    client.finish();
    project.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn variant_references_resolve_visible_aliases_and_unsaved_utf16_ranges() {
    let project = Project::new();
    let saved = "mod status;fn main()->i32{return 0;}";
    let child = "pub enum Status{Open,Closed}\nenum Private{Open}";
    let edited = r#"mod status;
use crate::status::Status as State;
fn main()->i32{let note='🦀';let first=State::Open;let next=crate::status::Status::Open;
    match next{State::Open=>{return 1;},State::Closed=>{return 0;},}}"#;
    project.package("", "variant_refs", "", saved);
    project.write("src/status.ox", child);
    let main = project.uri("src/main.ox");
    let status = project.uri("src/status.ox");
    let mut client = Client::spawn(&project, false);
    client.initialize(&project);
    client.open(&main, saved);
    client.open(&status, child);
    client.change(&main, 2, json!([{"text":edited}]));
    client.clean(&main);
    let mut expected = ["Open;let", "Open;\n", "Open=>"]
        .map(|needle| (main.as_str(), edited, needle, 4))
        .to_vec();
    check_references(&mut client, &status, child, "Open,", false, &expected);
    expected.push((&status, child, "Open,", 4));
    check_references(&mut client, &main, edited, "Open;\n", true, &expected);
    let private = edited.replace("Status::Open", "Private::Open");
    client.change(&main, 3, json!([{"text":private}]));
    check_references(&mut client, &main, &private, "Open;\n", true, &[]);
    check_references(&mut client, &status, child, "Open}", false, &[]);
    client.finish();
    assert_eq!(
        fs::read_to_string(project.0.join("src/main.ox")).unwrap(),
        saved
    );
    project.unchanged();
}

#[test]
fn field_and_variant_references_reject_incomplete_results_and_recover() {
    let project = Project::new();
    let mut text = String::from("enum Mode{On} struct Item{value:i32} fn main()->i32{");
    for i in 0..512 {
        text.push_str(&format!(
            "let item{i}=Item{{value:1}};let mode{i}=Mode::On;"
        ));
    }
    text.push_str("return 0;}");
    project.write("main.ox", &text);
    let path = project.uri("main.ox");
    let mut client = Client::spawn(&project, true);
    client.initialize(&project);
    client.open(&path, &text);
    for selection in ["On}", "value:i32"] {
        for include in [true, false] {
            let result = client.request(
                "textDocument/references",
                json!({"textDocument":{"uri":path},"position":position_at(&text,selection),
                     "context":{"includeDeclaration":include}}),
            );
            if include {
                assert!(
                    result["error"]["message"]
                        .as_str()
                        .is_some_and(|message| message.contains("limit")),
                    "{selection}: {result}"
                );
                assert!(result.get("result").is_none());
            } else {
                assert_eq!(
                    result["result"].as_array().map(Vec::len),
                    Some(512),
                    "{selection}: {result}"
                );
            }
        }
    }
    client.finish();
    project.unchanged();
}

#[test]
fn local_references_distinguish_lexical_and_pattern_bindings() {
    let project = Project::new();
    let saved = "fn main()->i32{return 0;}";
    let edited = r#"fn calculate(limit:i32)->i32 {
    let mut result=0;
    if limit > 0 { let note='🦀'; let part=1; result=part + 2; }
    else { let part=2; result=part + 3; }
    for part in 0..limit { result=part + 4; }
    return result;
}
struct Pair { first:i32, second:i32 }
enum Choice { Count(i32), Empty }
fn from_pattern(pair:Pair)->i32 {
    let Pair { first: changed, second: unused } = pair;
    let wrapped=Choice::Count(changed);
    match wrapped { Choice::Count(payload)=>{return payload;}, Choice::Empty=>{return 0;} }
}
fn main()->i32 {let part=0; return part;}
"#;
    project.package("", "local-references", "", saved);
    let uri = project.uri("src/main.ox");
    let mut client = Client::spawn(&project, false);
    client.initialize(&project);
    client.open(&uri, saved);
    client.change(&uri, 2, json!([{"text":edited}]));

    for (selection, include, width, expected) in [
        ("part=1", true, 4, &["part=1", "part + 2"][..]),
        ("part + 3", false, 4, &["part + 3"][..]),
        ("part in", true, 4, &["part in", "part + 4"][..]),
        ("changed,", true, 7, &["changed,", "changed);"][..]),
        ("payload;", true, 7, &["payload)", "payload;"][..]),
        ("wrapped {", false, 7, &["wrapped {"][..]),
        (
            "limit:i32",
            true,
            5,
            &["limit:i32", "limit > 0", "limit {"][..],
        ),
        (
            "result=0",
            false,
            6,
            &[
                "result=part + 2",
                "result=part + 3",
                "result=part + 4",
                "result;",
            ][..],
        ),
    ] {
        let response = client.request(
            "textDocument/references",
            json!({"textDocument":{"uri":uri},"position":position_at(edited,selection),
                "context":{"includeDeclaration":include}}),
        );
        let locations: Vec<_> = expected
            .iter()
            .map(|needle| {
                let start = position_at(edited, needle);
                let mut end = start.clone();
                end["character"] = json!(start["character"].as_u64().unwrap() + width);
                json!({"uri":uri,"range":{"start":start,"end":end}})
            })
            .collect();
        assert_eq!(
            response["result"],
            json!(locations),
            "{selection}: {response}"
        );
    }
    client.finish();
    assert_eq!(
        fs::read_to_string(project.0.join("src/main.ox")).unwrap(),
        saved
    );
    project.unchanged();
}

#[test]
fn rename_locals_checks_unsaved_scopes_and_preserves_shorthand_fields() {
    let project = Project::new();
    let saved = "fn main()->i32{return 0;}";
    let edited = r#"struct Pair { size:i32 }
fn adjust(initial:i32)->i32 {
    let Pair { size } = Pair { size:initial };
    let spare=3;
    if initial>0 {let amount=5; return size+amount;}
    let note='🦀'; return size+spare;
}
fn main()->i32{return adjust(1);}
"#;
    project.package("", "local-rename", "", saved);
    let uri = project.uri("src/main.ox");
    let mut client = Client::spawn(&project, false);
    let initialized = client.request(
        "initialize",
        json!({"rootUri":project.uri(""),
        "capabilities":{"workspace":{"workspaceEdit":{"documentChanges":true}}}}),
    );
    assert_eq!(
        initialized["result"]["capabilities"]["renameProvider"]["prepareProvider"],
        true
    );
    client.open(&uri, saved);
    client.change(&uri, 2, json!([{"text":edited}]));
    client.clean(&uri);

    let span = |needle, width| {
        let start = position_at(edited, needle);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        json!({"start":start,"end":end})
    };
    let prepare = |position| json!({"textDocument":{"uri":uri},"position":position});
    let rename = |name| {
        json!({"textDocument":{"uri":uri},
        "position":position_at(edited,"size+spare"),"newName":name})
    };
    let response = client.request(
        "textDocument/prepareRename",
        prepare(position_at(edited, "size+spare")),
    );
    assert_eq!(
        response["result"],
        json!({"range":span("size+spare", 4),"placeholder":"size"})
    );
    let response = client.request(
        "textDocument/prepareRename",
        prepare(position_at(edited, "size:i32")),
    );
    assert_eq!(response["result"], Value::Null);
    for bad in ["amount", "spare", "while", "two words", "1name"] {
        let response = client.request("textDocument/rename", rename(bad));
        assert_eq!(response["error"]["code"], -32803, "{bad}: {response}");
        assert!(response.get("result").is_none());
    }
    let response = client.request("textDocument/rename", rename("total"));
    assert_eq!(
        response["result"],
        json!({"documentChanges":[{
            "textDocument":{"uri":uri,"version":2},"edits":[
                {"range":span("size }", 4),"newText":"size: total"},
                {"range":span("size+amount", 4),"newText":"total"},
                {"range":span("size+spare", 4),"newText":"total"}
            ]
        }]})
    );
    let applied = edited
        .replace("{ size }", "{ size: total }")
        .replace("size+amount", "total+amount")
        .replace("size+spare", "total+spare");
    client.change(&uri, 3, json!([{"text":applied}]));
    client.clean(&uri);
    client.finish();

    let mut client = Client::spawn(&project, false);
    client.initialize(&project);
    client.open(&uri, edited);
    let response = client.request(
        "textDocument/rename",
        json!({"textDocument":{"uri":uri},
        "position":position_at(edited,"initial>0"),"newName":"input"}),
    );
    assert_eq!(
        response["result"],
        json!({"changes":{(uri.clone()):[
            {"range":span("initial:i32", 7),"newText":"input"},
            {"range":span("initial };", 7),"newText":"input"},
            {"range":span("initial>0", 7),"newText":"input"}
        ]}})
    );
    client.finish();
    assert_eq!(
        fs::read_to_string(project.0.join("src/main.ox")).unwrap(),
        saved
    );
    project.unchanged();
}

#[test]
fn signature_help_tracks_imported_nested_and_new_arguments_in_unsaved_buffers() {
    let project = Project::new();
    let source = r#"mod math;
use crate::math::combine as mix;
fn one(value:i32)->i32 { return value; }
fn default_value()->i32 { return 0; }
fn main()->i32 {
    let data=[20, 22];
    let note='🦀'; let result=mix(one(1), /* second */ &data);
    let other=crate::math::combine(1, &data);
    return result+other+default_value();
}
"#;
    let original = "pub fn combine(count:i32, data:&[i32])->i32 { return count+data[0]; }";
    let edited =
        "pub fn combine(amount: i32, /* 🦀 */ values: &[i32]) -> i32 { return amount+values[0]; }";
    project.package("", "signature-help", "", source);
    project.write("src/math.ox", original);
    let main = project.uri("src/main.ox");
    let math = project.uri("src/math.ox");
    let mut client = Client::spawn(&project, false);
    client.initialize(&project);
    client.open(&main, source);
    client.open(&math, edited);
    let label = "fn combine(amount: i32, /* 🦀 */ values: &[i32]) -> i32";
    let combine = json!([{"label":"amount: i32"},{"label":"values: &[i32]"}]);
    for (needle, active, label, parameters) in [
        ("one(1)", Some(0), label, combine.clone()),
        (
            "1), /* second */",
            Some(0),
            "fn one(value:i32)->i32",
            json!([{"label":"value:i32"}]),
        ),
        ("/* second */", Some(1), label, combine.clone()),
        ("&data);\n    return", Some(1), label, combine.clone()),
        (");\n}", None, "fn default_value()->i32", json!([])),
    ] {
        let response = client.request(
            "textDocument/signatureHelp",
            json!({"textDocument":{"uri":main},"position":position_at(source, needle)}),
        );
        assert_eq!(
            response["result"]["signatures"],
            json!([{"label":label,"parameters":parameters}]),
            "{response}"
        );
        assert_eq!(
            response["result"]["activeParameter"],
            json!(active),
            "{response}"
        );
    }
    let outside = client.request(
        "textDocument/signatureHelp",
        json!({"textDocument":{"uri":main},"position":position_at(source, "let note")}),
    );
    assert_eq!(outside.get("result"), Some(&Value::Null), "{outside}");

    let pending = source.replace("mix(one(1), /* second */ &data)", "mix(one(1),  )");
    client.change(&main, 2, json!([{"text":pending}]));
    let response = client.request(
        "textDocument/signatureHelp",
        json!({"textDocument":{"uri":main},"position":position_at(&pending, " );")}),
    );
    assert_eq!(response["result"]["activeParameter"], 1, "{response}");
    assert_eq!(
        response["result"]["signatures"],
        json!([{"label":label,"parameters":combine}])
    );
    client.finish();
    assert_eq!(
        fs::read_to_string(project.0.join("src/math.ox")).unwrap(),
        original
    );
    assert_eq!(
        fs::read_to_string(project.0.join("src/main.ox")).unwrap(),
        source
    );
    project.unchanged();
}

#[test]
fn hover_shows_declarations_from_unsaved_sources() {
    let p = Project::new();
    let source = "mod math;\nuse crate::math::twice as compute;\nstruct Counter{value:i32}\nfn main()->i32{let note='🦀';let total:i32=compute(21);let count=Counter{value:total};return count.value;}";
    let saved_module = "pub fn twice(amount:i32)->i32{return amount+amount;}";
    let edited_module = "pub fn twice(input:i32) -> i32 {return input+input;}";
    p.write("main.ox", source);
    p.write("math.ox", saved_module);
    let main = p.uri("main.ox");
    let math = p.uri("math.ox");
    let mut client = Client::spawn(&p, true);
    client.initialize(&p);
    client.open(&main, source);
    client.open(&math, edited_module);
    for (uri, text, needle, expected) in [
        (
            &main,
            source,
            "compute(21)",
            "pub fn twice(input:i32) -> i32",
        ),
        (&main, source, "total};", "let total:i32"),
        (&main, source, "value;", "value:i32"),
        (&main, source, "Counter{value:total", "struct Counter"),
        (&math, edited_module, "input:i32", "input:i32"),
        (&math, edited_module, "input+input", "input:i32"),
    ] {
        let response = client.request(
            "textDocument/hover",
            json!({"textDocument":{"uri":uri},"position":position_at(text,needle)}),
        );
        assert_eq!(
            response["result"],
            json!({"contents":{"kind":"plaintext","value":expected}}),
            "{needle}: {response}"
        );
    }
    let response = client.request(
        "textDocument/hover",
        json!({"textDocument":{"uri":main},"position":position_at(source,"21)")}),
    );
    assert_eq!(response.get("result"), Some(&Value::Null), "{response}");
    client.finish();
    assert_eq!(
        fs::read_to_string(p.0.join("math.ox")).unwrap(),
        saved_module
    );
    p.unchanged();
}

#[test]
fn local_reference_navigation_follows_borrows_fields_calls_and_scope() {
    let p = Project::new();
    let text = "struct V{x:i32}\nfn bump(v:&mut V)->(){v.x=v.x+1;return;}\nfn relay(input:&mut V)->i32{\nlet parent=&mut *input;\nif true{\nlet child=&mut *parent;\nbump(&mut *child);\nchild.x=42;\n}\nreturn parent.x;\n}\nfn main()->i32{let mut value=V{x:0};let local=&mut value;return relay(&mut *local);}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    c.clean(&path);
    for (use_site, declaration, width) in [
        ("input;", "input:", 5),
        ("parent;", "parent=", 6),
        ("child);", "child=", 5),
        ("child.x=", "child=", 5),
        ("parent.x;", "parent=", 6),
        ("value;", "value=", 5),
        ("local);", "local=", 5),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(text,use_site)}),
        );
        let start = position_at(text, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":path,"range":{"start":start,"end":end}}]),
            "{use_site}: {result}"
        );
    }
    let invalid = text.replace("return parent.x;", "return child.x;");
    c.change(&path, 2, json!([{"text":invalid}]));
    let mut position = position_at(&invalid, "return child.x;");
    position["character"] = json!(position["character"].as_u64().unwrap() + 7);
    let result = c.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":path},"position":position}),
    );
    assert!(result.get("error").is_none(), "{result}");
    assert_eq!(result.get("result"), Some(&Value::Null));
    assert!(!c.diagnostics[&path]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.finish();
    p.unchanged();
}

#[test]
fn definition_navigation_distinguishes_parameters_locals_and_function_calls() {
    let p = Project::new();
    let text="fn square(value:i32)->i32 {\nlet c='🦀';\nlet mut total=value;\ntotal=total+1;\nreturn total;\n}\nfn main()->i32{return square(41);}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    for (needle, line, start, end) in [
        ("square(41)", 0, 3, 9),
        ("value;", 0, 10, 15),
        ("total+1", 2, 8, 13),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(text,needle)}),
        );
        assert_eq!(
            result["result"],
            json!([{"uri":path,"range":{"start":{"line":line,"character":start},"end":{"line":line,"character":end}}}]),
            "{result}"
        );
    }
    let position = position_at(text, "🦀");
    let mut split = position.clone();
    split["character"] = json!(position["character"].as_u64().unwrap() + 1);
    assert_eq!(
        c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":split})
        )["error"]["code"],
        -32803
    );
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn function_definitions_follow_import_aliases_unsaved_lines_and_privacy() {
    let p = Project::new();
    let main="mod math;use crate::math::answer as value;fn main()->i32{return value()+crate::math::answer();}";
    p.package("", "app", "", main);
    p.write(
        "src/math.ox",
        "pub fn answer()->i32{return 42;}fn private()->i32{return 1/0;}",
    );
    let path = p.uri("src/main.ox");
    let library = p.uri("src/math.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, main);
    c.open(
        &library,
        "\n\n\npub fn answer()->i32{return 42;}fn private()->i32{return 1/0;}",
    );
    for needle in ["value()+", "answer();"] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(main,needle)}),
        );
        assert_eq!(
            result["result"],
            json!([{"uri":library,"range":{"start":{"line":3,"character":7},"end":{"line":3,"character":13}}}]),
            "{result}"
        );
    }
    let bad = "mod math;fn main()->i32{return crate::math::private();}";
    c.change(&path, 2, json!([{"text":bad}]));
    assert!(!c.diagnostics[&path]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    let result = c.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":path},"position":position_at(bad,"private();")}),
    );
    assert_eq!(result["result"], Value::Null, "{result}");
    assert!(result.get("error").is_none());
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn type_definitions_follow_aliases_qualified_names_and_unsaved_declarations() {
    let p = Project::new();
    let main = "mod shapes;use crate::shapes::Point as Dot;use crate::shapes::Choice as Selected;\nfn inspect(p:&Dot)->crate::shapes::Choice{let local:Dot=crate::shapes::Point{x:42};return crate::shapes::Choice::One(local.x); }\nfn main()->i32{let value=Selected::None;match value{Selected::None=>{return 42;},Selected::One(n)=>{return n;},}}";
    p.package("", "app", "", main);
    let declared = "pub struct Point{pub x:i32}\npub enum Choice{One(i32),None}\nstruct Hidden{n:i32}\nenum HiddenChoice{Only}\n";
    p.write("src/shapes.ox", declared);
    let path = p.uri("src/main.ox");
    let library = p.uri("src/shapes.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, main);
    let unsaved = format!("\n// 🦀\n{declared}");
    c.open(&library, &unsaved);
    c.clean(&path);
    for (needle, declaration, width) in [
        ("Dot)->", "Point{", 5),
        ("Dot=", "Point{", 5),
        ("Point{x:42}", "Point{", 5),
        ("Choice{let", "Choice{", 6),
        ("One(local", "One(i32)", 3),
        ("None;", "None}", 4),
        ("None=>", "None}", 4),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(main,needle)}),
        );
        let start = position_at(&unsaved, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":library,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
    }
    let invalid = "mod shapes;fn inspect(p:&crate::shapes::Hidden)->(){return;}fn main()->i32{let secret=crate::shapes::HiddenChoice::Only;return 42;}";
    c.change(&path, 2, json!([{"text":invalid}]));
    for needle in ["Hidden)", "Only;"] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(invalid,needle)}),
        );
        assert!(result.get("error").is_none(), "{result}");
        assert_eq!(result["result"], Value::Null, "{result}");
    }
    c.finish();
    p.unchanged();
}

#[test]
fn type_definitions_follow_generic_annotations_and_type_parameters() {
    let p = Project::new();
    let text = "struct Point{x:i32}\nstruct Wrapper<T>{value:T}\nstruct T{flag:bool}\nfn inspect(value:&Wrapper<Wrapper<Point>>)->(){return;}\nfn keep<T>(value:T)->T{return value;}\nfn main()->i32{return 42;}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    c.clean(&path);
    for (needle, declaration, width) in [
        ("Wrapper<Wrapper", "Wrapper<T>", 7),
        ("Wrapper<Point", "Wrapper<T>", 7),
        ("Point>>", "Point{", 5),
        ("T)->T", "T>(value:T)", 1),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(text,needle)}),
        );
        let start = position_at(text, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":path,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
    }
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn record_constructor_and_pattern_fields_navigate_to_their_visible_declarations() {
    let p = Project::new();
    let main = "mod shapes;use crate::shapes::Point as Dot;\nstruct Other{value:i32}\nfn main()->i32{let input=Dot{value:42};let Dot{value:answer}=input;return answer;}";
    p.package("", "app", "", main);
    let declared = "pub struct Point{pub value:i32}\npub struct Hidden{secret:i32}";
    p.write("src/shapes.ox", declared);
    let path = p.uri("src/main.ox");
    let library = p.uri("src/shapes.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, main);
    let unsaved = declared.replace("pub value", "/* 🦀 */ pub value");
    c.open(&library, &unsaved);
    c.clean(&path);
    for (needle, declaration, width) in [
        ("value:42", "value:i32", 5),
        ("value:answer", "value:i32", 5),
        ("Dot{value:answer", "Point{", 5),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(main,needle)}),
        );
        let start = position_at(&unsaved, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":library,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
    }
    let uses = ["value:42", "value:answer"].map(|needle| (path.as_str(), main, needle, 5));
    check_references(&mut c, &library, &unsaved, "value:i32", false, &uses);
    check_references(&mut c, &path, main, "value:answer", false, &uses);
    let invalid =
        "mod shapes;fn main()->i32{let hidden=crate::shapes::Hidden{secret:42};return 0;}";
    c.change(&path, 2, json!([{"text":invalid}]));
    let result = c.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":path},"position":position_at(invalid,"secret:")}),
    );
    assert!(result.get("error").is_none(), "{result}");
    assert_eq!(result["result"], Value::Null, "{result}");
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn field_access_definitions_follow_typed_projections_and_unsaved_declarations() {
    let p = Project::new();
    let main = "mod shapes;use crate::shapes::Outer as Root;
struct Other{value:i32}
fn read(root:&Root)->i32{return root.inner.value;}
fn main()->i32{let mut root=Root{inner:crate::shapes::Inner{value:0}};root.inner.value=42;return read(&root);}";
    p.package("", "app", "", main);
    let declared = "pub struct Inner{pub value:i32}\npub struct Outer{pub inner:Inner}\n";
    p.write("src/shapes.ox", declared);
    let path = p.uri("src/main.ox");
    let library = p.uri("src/shapes.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, main);
    let unsaved = format!("\n{declared}").replace("pub value", "/* 🦀 */ pub value");
    c.open(&library, &unsaved);
    c.clean(&path);
    for (needle, declaration, width) in [
        ("inner.value;", "inner:Inner", 5),
        ("value;", "value:i32", 5),
        ("inner.value=42", "inner:Inner", 5),
        ("value=42", "value:i32", 5),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(main,needle)}),
        );
        let start = position_at(&unsaved, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":library,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
    }
    for (selection, needles, declaration) in [
        (
            "inner.value;",
            ["inner:crate", "inner.value;", "inner.value=42"],
            "inner:Inner",
        ),
        ("value=42", ["value:0", "value;", "value=42"], "value:i32"),
    ] {
        let mut expected = needles
            .map(|needle| (path.as_str(), main, needle, 5))
            .to_vec();
        check_references(&mut c, &library, &unsaved, declaration, false, &expected);
        expected.push((&library, &unsaved, declaration, 5));
        check_references(&mut c, &path, main, selection, true, &expected);
    }
    let hidden = unsaved.replace("pub value", "value");
    c.change(&library, 2, json!([{"text":hidden}]));
    let result = c.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":path},"position":position_at(main,"value;")}),
    );
    assert!(result.get("error").is_none(), "{result}");
    assert_eq!(result.get("result"), Some(&Value::Null));
    check_references(&mut c, &path, main, "value;", true, &[]);
    c.finish();
    p.unchanged();
}

#[test]
fn returned_borrow_projections_keep_call_and_return_fields_distinct() {
    let p = Project::new();
    let saved = "struct P { x: i32 }
struct R { value: P }
struct T { value: R }
fn get(r: &R) -> &P { return &r.value; }
fn read(t: &T) -> i32 {
    let p = get(&*t.value);
    return p.x;
}
fn main() -> i32 {
    let t = T { value: R { value: P { x: 42 } } };
    return read(&t);
}";
    p.write("main.ox", saved);
    let text = saved.replace("get(&*t.value)", "get(&*t /* 🦀 */ . value)");
    let uri = p.uri("main.ox");
    let mut client = Client::spawn(&p, true);
    client.initialize(&p);
    client.open(&uri, &text);
    client.clean(&uri);
    for (needle, declaration, initializer) in [
        ("value);", "value: R }", "value: R {"),
        ("value; }", "value: P }", "value: P {"),
    ] {
        let result = client.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":uri},"position":position_at(&text,needle)}),
        );
        let start = position_at(&text, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + 5);
        assert_eq!(
            result["result"],
            json!([{"uri":uri,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
        let uses = [needle, initializer].map(|name| (uri.as_str(), text.as_str(), name, 5));
        check_references(&mut client, &uri, &text, needle, false, &uses);
    }
    client.finish();
    p.unchanged();
}

#[test]
fn borrowed_record_fields_and_roots_navigate_to_unsaved_declarations() {
    let p = Project::new();
    let saved = "struct Inner { data: [i32; 2] }
struct Outer { inner: Inner }
fn first(items: &[i32]) -> i32 { return items[0]; }
fn inspect(root: &Outer) -> i32 {
    let loan = &*root.inner;
    let a = first(&*loan.data[0..1]);
    return a + first(&*root.inner.data);
}
fn main() -> i32 {
    let root = Outer { inner: Inner { data: [21, 22] } };
    return inspect(&root);
}";
    p.write("main.ox", saved);
    let text = saved.replace("struct Inner { data", "struct Inner { /* 🦀 */ data");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, &text);
    c.clean(&path);
    for (needle, declaration, width) in [
        ("root.inner;", "root: &Outer", 4),
        ("inner;", "inner: Inner", 5),
        ("loan.data[0..1]", "loan = &*root.inner", 4),
        ("data[0..1]", "data: [i32; 2]", 4),
        ("inner.data)", "inner: Inner", 5),
        ("data);", "data: [i32; 2]", 4),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(&text,needle)}),
        );
        let start = position_at(&text, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":path,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
    }
    for (selection, needles, width) in [
        ("data[0..1]", ["data[0..1]", "data);", "data: [21"], 4),
        ("inner;", ["inner;", "inner.data)", "inner: Inner {"], 5),
    ] {
        let uses = needles.map(|needle| (path.as_str(), text.as_str(), needle, width));
        check_references(&mut c, &path, &text, selection, false, &uses);
    }
    c.finish();
    p.unchanged();
}

#[test]
fn field_access_definition_uses_original_generic_field_name() {
    let p = Project::new();
    let text = "struct Item<T>{value:T}\nfn get(item:&Item<i32>)->i32{return item.value;}\nfn main()->i32{let item=Item::<i32>{value:42};return get(&item);}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    c.clean(&path);
    let result = c.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":path},"position":position_at(text,"value;")}),
    );
    let start = position_at(text, "value:T");
    let mut end = start.clone();
    end["character"] = json!(start["character"].as_u64().unwrap() + 5);
    assert_eq!(
        result["result"],
        json!([{"uri":path,"range":{"start":start,"end":end}}]),
        "{result}"
    );
    let uses = ["value;", "value:42", "value:T"].map(|needle| (path.as_str(), text, needle, 5));
    check_references(&mut c, &path, text, "value:42", true, &uses);
    c.finish();
    p.unchanged();
}

#[test]
fn variant_definitions_follow_generic_construction_and_match_patterns() {
    let p = Project::new();
    let text = "enum Wrong { Some }\nenum Choice<T> { None, Some(T) }\nfn main()->i32{let chosen=Choice::<i32>::Some(42);match chosen{Choice::Some(number)=>{return number;},Choice::None=>{return 0;},}}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    c.clean(&path);
    for (needle, declaration, width) in [
        ("Some(42)", "Some(T)", 4),
        ("Some(number)", "Some(T)", 4),
        ("None=>", "None,", 4),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(text,needle)}),
        );
        let start = position_at(text, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":path,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
    }
    c.finish();
    p.unchanged();
}

#[test]
fn document_outline_uses_declarations_and_survives_body_type_errors() {
    let p = Project::new();
    let text="pub struct Pair{pub left:i32,right:i32}\npub enum Choice{Yes(i32),No}\nfn main()->i32{return missing;}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    let result = c.request(
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":path}}),
    );
    let entries = result["result"].as_array().expect("missing outline");
    assert_eq!(entries.len(), 7, "{result}");
    for (name, kind, container) in [
        ("Pair", 23, None),
        ("left", 8, Some("Pair")),
        ("right", 8, Some("Pair")),
        ("Choice", 10, None),
        ("Yes", 22, Some("Choice")),
        ("No", 22, Some("Choice")),
        ("main", 12, None),
    ] {
        let entry = entries.iter().find(|entry| entry["name"] == name).unwrap();
        assert_eq!(entry["kind"], kind);
        assert_eq!(entry["location"]["uri"], path);
        assert_eq!(
            entry.get("containerName").and_then(Value::as_str),
            container
        );
    }
    assert!(!c.diagnostics[&path]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn workspace_symbol_search_keeps_same_names_distinct_and_reads_buffers() {
    let p = Project::new();
    p.write("oxid.toml","[workspace]\nedition=\"typed-preview\"\nmembers=[\"one\",\"two\"]\ndefault-members=[\"one\"]\n");
    for name in ["one", "two"] {
        p.package(
            &format!("{name}/"),
            name,
            "kind=\"lib\"\nentry=\"src/main.ox\"\n",
            "pub fn shared()->i32{return 42;}",
        );
    }
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    let result = c.request("workspace/symbol", json!({"query":"shared"}));
    let entries = result["result"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "{result}");
    assert_ne!(entries[0]["location"]["uri"], entries[1]["location"]["uri"]);
    let one = p.uri("one/src/main.ox");
    c.open(&one, "pub fn only_buffer()->i32{return 42;}");
    let result = c.request("workspace/symbol", json!({"query":"only_buffer"}));
    assert_eq!(result["result"].as_array().unwrap().len(), 1);
    assert_eq!(result["result"][0]["location"]["uri"], one);
    let result = c.request("workspace/symbol", json!({"query":"shared"}));
    assert_eq!(result["result"].as_array().unwrap().len(), 1);
    assert_eq!(
        result["result"][0]["location"]["uri"],
        p.uri("two/src/main.ox")
    );
    c.finish();
    p.unchanged();
}

#[test]
fn range_index_definition_is_visible_only_inside_its_loop() {
    let p = Project::new();
    let text =
        "fn main()->i32{let mut total=0;for index in 0..2 {total=total+index;}return total;}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    let result = c.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":path},"position":position_at(text,"index;")}),
    );
    let start = position_at(text, "index in");
    let mut end = start.clone();
    end["character"] = json!(start["character"].as_u64().unwrap() + 5);
    assert_eq!(
        result["result"],
        json!([{"uri":path,"range":{"start":start,"end":end}}]),
        "{result}"
    );
    let bad = text.replace("return total;", "return index;");
    c.change(&path, 2, json!([{"text":bad}]));
    let prefix = bad.rfind("index;").unwrap();
    let position = json!({"line":0,"character":bad[..prefix].encode_utf16().count()});
    let result = c.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":path},"position":position}),
    );
    assert_eq!(result["result"], Value::Null, "{result}");
    assert!(result.get("error").is_none());
    c.finish();
    p.unchanged();
}

#[test]
fn symbol_limit_is_enforced_before_publication_and_narrow_queries_still_work() {
    let p = Project::new();
    let source = |fields: usize| {
        format!(
            "struct Many{{{}}}\nfn main()->i32{{return 0;}}",
            (0..fields)
                .map(|index| format!("field_{index}:i32,"))
                .collect::<String>()
        )
    };
    let text = source(4094);
    p.package("", "app", "", &text);
    let path = p.uri("src/main.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, &text);
    let result = c.request(
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":path}}),
    );
    assert_eq!(result["result"].as_array().unwrap().len(), 4096, "{result}");
    c.change(&path, 2, json!([{"text":source(4095)}]));
    let result = c.request(
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":path}}),
    );
    assert_eq!(result["error"]["code"], -32803, "{result}");
    assert!(result["error"]["message"]
        .as_str()
        .unwrap()
        .contains("too many symbols"));
    let result = c.request("workspace/symbol", json!({"query":"field_4094"}));
    assert_eq!(result["result"].as_array().unwrap().len(), 1, "{result}");
    assert_eq!(result["result"][0]["name"], "field_4094");
    c.finish();
    p.unchanged();
}

#[test]
fn generic_instantiations_navigate_to_the_original_function_declaration() {
    let p = Project::new();
    let text="fn identity<T>(value:T)->T{return value;}\nfn main()->i32{let ignored=identity::<bool>(true);return identity::<i32>(42);}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    for needle in ["identity::<bool>", "identity::<i32>"] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":path},"position":position_at(text,needle)}),
        );
        assert_eq!(
            result["result"],
            json!([{"uri":path,"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":11}}}]),
            "{result}"
        );
    }
    c.finish();
    p.unchanged();
}
fn completion_at(client: &mut Client, path: &str, text: &str, needle: &str, prefix: u64) -> Value {
    let mut position = position_at(text, needle);
    position["character"] = json!(position["character"].as_u64().unwrap() + prefix);
    let response = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":path},"position":position}),
    );
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

#[test]
fn completion_uses_unsaved_local_names_and_utf16_whole_word_edits() {
    let p = Project::new();
    let disk = "fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let text = "/*🦀*/fn answer()->i32{return 42;}\r\nfn main()->i32{/*🦀*/let answer_local=42;return ans_suffix;}";
    let mut c = Client::spawn(&p, true);
    let initialized = c.request("initialize", json!({"rootUri":p.uri(""),"capabilities":{}}));
    assert_eq!(
        initialized["result"]["capabilities"]["completionProvider"]["resolveProvider"],
        false
    );
    c.open(&path, text);
    let result = completion_at(&mut c, &path, text, "ans_suffix", 3);
    let items = result["items"].as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["answer", "answer_local"]
    );
    let start = position_at(text, "ans_suffix");
    let mut end = start.clone();
    end["character"] = json!(end["character"].as_u64().unwrap() + 10);
    for item in items {
        assert_eq!(item["textEdit"]["range"], json!({"start":start,"end":end}));
        assert_eq!(item["textEdit"]["newText"], item["label"]);
    }
    assert_eq!(result["isIncomplete"], false);
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
}

#[test]
fn completion_respects_generic_parameters_block_exits_and_later_declarations() {
    let p = Project::new();
    let text = "fn inspect<T>(parameter:i32)->i32{let parent=1;if true{let child=2;let parent=3;return child+parameter+parent;}let later=4;return parent;}fn main()->i32{return inspect::<()> (0);}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    let inner = completion_at(&mut c, &path, text, "child+parameter", 0);
    let names: Vec<_> = inner["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    for expected in ["T", "parameter", "parent", "child"] {
        assert!(names.contains(&expected), "{inner}");
    }
    assert!(!names.contains(&"later"));
    let outer = completion_at(&mut c, &path, text, "parent;}fn main", 0);
    let names: Vec<_> = outer["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"later"));
    assert!(!names.contains(&"child"));
    let parent = inner["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["label"] == "parent")
        .collect::<Vec<_>>();
    assert_eq!(parent.len(), 1);
    assert_eq!(parent[0]["detail"], "local variable");
    c.finish();
    p.unchanged();
}

#[test]
fn completion_handles_range_pattern_and_reference_bindings_only_in_scope() {
    let p = Project::new();
    let text="struct V{x:i32}enum E{Some(i32),None}fn main()->i32{let v=V{x:42};let r=&v;let V{x:field}=v;for index in 0..1{let choice=E::Some(42);match choice{E::Some(payload)=>{return payload+index+field;},E::None=>{},}}return field;}";
    p.write("main.ox", text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    let inside = completion_at(&mut c, &path, text, "payload+index", 0);
    let names: Vec<_> = inside["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    for expected in ["payload", "index", "field", "r"] {
        assert!(names.contains(&expected), "{inside}");
    }
    let outside = completion_at(&mut c, &path, text, "return field;}", 7);
    let names: Vec<_> = outside["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"payload") && !names.contains(&"index"));
    assert!(names.contains(&"r"));
    c.finish();
    p.unchanged();
}

#[test]
fn completion_suppresses_comments_literals_members_and_qualified_paths() {
    let p = Project::new();
    let disk = "fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    for (version, text, needle, width) in [
        (
            1,
            "fn main()->i32{/*return main*/return 0;}",
            "return main",
            3,
        ),
        (
            2,
            "fn main()->i32{//return main\nreturn 0;}",
            "return main",
            3,
        ),
        (
            3,
            "fn main()->i32{let text=\"return main\";return 0;}",
            "return main",
            3,
        ),
        (4, "fn main()->i32{let scalar='A';return 0;}", "A'", 0),
        (
            5,
            "struct V{x:i32}fn main()->i32{let v=V{x:42};return v.x;}",
            "x;}",
            0,
        ),
        (6, "fn main()->i32{return crate::helper();}", "helper();", 2),
    ] {
        if version == 1 {
            c.open(&path, text);
        } else {
            c.change(&path, version, json!([{"text":text} ]));
        }
        let result = completion_at(&mut c, &path, text, needle, width);
        if version == 5 {
            assert_eq!(completion_labels(&result), ["x"]);
            assert_eq!(result["items"][0]["kind"], 5);
        } else {
            assert_eq!(result["items"], json!([]), "{text}: {result}");
        }
    }
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
}

#[test]
fn completion_keywords_survive_partial_syntax_and_reject_unsynchronized_buffers() {
    let p = Project::new();
    let text = "fn main()->i32{ret";
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    let result = completion_at(&mut c, &path, text, "ret", 3);
    assert_eq!(
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["return"]
    );
    let bad = c.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":path},"position":{"line":-1,"character":0}}),
    );
    assert_eq!(bad["error"]["code"], -32803);
    c.change(&path,2,json!([{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":0}},"text":""}]));
    assert_eq!(
        c.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":path},"position":{"line":0,"character":0}})
        )["error"]["code"],
        -32803
    );
    c.change(&path, 3, json!([{"text":text}]));
    assert_eq!(
        completion_at(&mut c, &path, text, "ret", 3)["items"][0]["label"],
        "return"
    );
    c.finish();
    p.unchanged();
}

#[test]
fn completion_caps_results_and_narrows_large_name_sets() {
    let p = Project::new();
    let mut text = String::new();
    for n in 0..600 {
        text.push_str(&format!("fn item{n:04}()->i32{{return 0;}}"));
    }
    text.push_str("fn main()->i32{return item0599();}");
    p.write("main.ox", &text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, &text);
    let broad = completion_at(&mut c, &path, &text, "item0599();", 4);
    assert_eq!(broad["isIncomplete"], true);
    assert_eq!(broad["items"].as_array().unwrap().len(), 512);
    let narrow = completion_at(&mut c, &path, &text, "item0599();", 8);
    assert_eq!(narrow["isIncomplete"], false);
    assert_eq!(narrow["items"].as_array().unwrap().len(), 1);
    assert_eq!(narrow["items"][0]["label"], "item0599");
    c.finish();
    p.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn completion_follows_current_module_names_and_unsaved_import_aliases() {
    let p = Project::new();
    let disk =
        "mod helper;use crate::helper::answer as imported;fn main()->i32{return imported();}";
    p.package("", "completion", "", disk);
    p.write(
        "src/helper.ox",
        "pub fn answer()->i32{return 42;}fn hidden()->i32{return 0;}",
    );
    let path = p.uri("src/main.ox");
    let text = disk
        .replace("as imported", "as updated")
        .replace("return imported()", "return upd()");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, &text);
    let result = completion_at(&mut c, &path, &text, "upd();", 3);
    assert_eq!(
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["updated"]
    );
    assert_eq!(result["items"][0]["detail"], "import");
    c.finish();
    p.unchanged();
}

#[test]
fn completion_candidate_limit_preserves_narrow_queries_after_exhaustion() {
    let p = Project::new();
    let mut text = String::new();
    for n in 0..4097 {
        text.push_str(&format!("fn item{n:04}()->i32{{return 0;}}"));
    }
    text.push_str("fn main()->i32{return item4096();}");
    p.write("main.ox", &text);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, &text);
    let mut position = position_at(&text, "item4096();");
    position["character"] = json!(position["character"].as_u64().unwrap() + 4);
    let exhausted = c.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":path},"position":position}),
    );
    assert_eq!(exhausted["error"]["code"], -32803, "{exhausted}");
    assert!(
        exhausted["error"]["message"]
            .as_str()
            .unwrap()
            .contains("completion candidates"),
        "{exhausted}"
    );
    assert!(exhausted.get("result").is_none());
    let narrow = completion_at(&mut c, &path, &text, "item4096();", 8);
    assert_eq!(narrow["items"].as_array().unwrap().len(), 1);
    assert_eq!(narrow["items"][0]["label"], "item4096");
    c.finish();
    p.unchanged();
}

#[test]
fn completion_suggests_nominal_type_parameters_inside_their_declarations() {
    for text in [
        "struct Holder<Thing>{value:Thi}fn main()->i32{return 0;}",
        "enum Choice<Thing>{Some(Thi),None}fn main()->i32{return 0;}",
    ] {
        let p = Project::new();
        p.write("main.ox", text);
        let path = p.uri("main.ox");
        let mut c = Client::spawn(&p, true);
        c.initialize(&p);
        c.open(&path, text);
        let needle = if text.starts_with("struct") {
            "Thi}"
        } else {
            "Thi)"
        };
        let result = completion_at(&mut c, &path, text, needle, 3);
        assert_eq!(result["items"].as_array().unwrap().len(), 1, "{result}");
        assert_eq!(result["items"][0]["label"], "Thing");
        assert_eq!(result["items"][0]["detail"], "type parameter");
        c.finish();
        p.unchanged();
    }
}

fn completion_labels(result: &Value) -> Vec<&str> {
    result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect()
}

#[test]
fn qualified_completion_supports_empty_endpoints_eof_and_whole_word_utf16_edits() {
    let p = Project::new();
    let disk = "fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let declarations = "fn answer()->i32{return 42;}struct Point{x:i32}enum Choice{A,B}\r\n";
    let mut c = Client::spawn(&p, true);
    let initialized = c.request("initialize", json!({"rootUri":p.uri(""),"capabilities":{}}));
    assert_eq!(
        initialized["result"]["capabilities"]["completionProvider"]["triggerCharacters"],
        json!([":", "."])
    );
    let mut text = format!("{declarations}fn main()->i32{{let c='🦀';return crate::;}}");
    c.open(&path, &text);
    let empty = completion_at(&mut c, &path, &text, "crate::;", 7);
    assert_eq!(
        completion_labels(&empty),
        ["Choice", "Point", "answer", "main"]
    );
    let start = position_at(&text, "crate::;");
    let caret = json!({"line":start["line"],"character":start["character"].as_u64().unwrap()+7});
    for item in empty["items"].as_array().unwrap() {
        assert_eq!(
            item["textEdit"]["range"],
            json!({"start":caret,"end":caret})
        );
        assert_eq!(item["textEdit"]["newText"], item["label"]);
    }
    text = format!("{declarations}fn main()->i32{{let c='🦀';return crate::ans_suffix;}}");
    c.change(&path, 2, json!([{"text":text}]));
    let partial = completion_at(&mut c, &path, &text, "ans_suffix", 3);
    assert_eq!(completion_labels(&partial), ["answer"]);
    let start = position_at(&text, "ans_suffix");
    let end = json!({"line":start["line"],"character":start["character"].as_u64().unwrap()+10});
    assert_eq!(
        partial["items"][0]["textEdit"]["range"],
        json!({"start":start,"end":end})
    );
    assert_eq!(partial["items"][0]["kind"], 3);
    text = format!("{declarations}fn main()->i32{{return crate::");
    c.change(&path, 3, json!([{"text":text}]));
    let eof = completion_at(&mut c, &path, &text, "crate::", 7);
    assert_eq!(
        completion_labels(&eof),
        ["Choice", "Point", "answer", "main"]
    );
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
    // The same explicit editor hole never becomes ordinary check authority.
    p.write("main.ox", &text);
    let checked = p
        .command()
        .args(["check", "--edition", "typed-preview", "main.ox"])
        .output()
        .unwrap();
    assert!(!checked.status.success());
    let error = String::from_utf8(checked.stderr).unwrap();
    assert!(
        error.contains("parse") && !error.contains("E0500"),
        "{error}"
    );
    p.unchanged();
}

#[test]
fn enum_variant_completion_uses_unsaved_names_and_utf16_word_replacements() {
    let p = Project::new();
    let disk = "enum State{Saved,Waiting}fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let text = "enum State<T>{Ready(T),Waiting}\r\nfn main()->i32{let c='🦀';let value=State::Re_suffix;return 0;}";
    c.open(&path, text);
    let result = completion_at(&mut c, &path, text, "Re_suffix", 2);
    assert_eq!(completion_labels(&result), ["Ready"]);
    let item = &result["items"][0];
    assert_eq!(item["kind"], 20);
    assert_eq!(item["detail"], "variant");
    let start = position_at(text, "Re_suffix");
    let end = json!({"line":start["line"],"character":start["character"].as_u64().unwrap()+9});
    assert_eq!(item["textEdit"]["range"], json!({"start":start,"end":end}));
    let updated = text.replace("Ready(T)", "Done(T)").replace("Re_suffix", "");
    c.change(&path, 2, json!([{"text":updated}]));
    let result = completion_at(&mut c, &path, &updated, "State::", 7);
    assert_eq!(completion_labels(&result), ["Done", "Waiting"]);
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
}

#[test]
fn enum_variant_completion_respects_visibility_and_import_positions() {
    let p = Project::new();
    let disk = "mod response;fn main()->i32{return 0;}";
    p.package("", "variant_completion", "", disk);
    let response = "pub enum Public{Ready,Waiting}enum Private{Hidden}pub struct Record{value:i32}";
    p.write("src/response.ox", response);
    let path = p.uri("src/main.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    let text = "mod response;fn main()->i32{let value=crate::response::Public::;return 0;}";
    c.open(&path, text);
    let qualifier = "crate::response::Public::";
    let result = completion_at(&mut c, &path, text, qualifier, qualifier.len() as u64);
    assert_eq!(completion_labels(&result), ["Ready", "Waiting"]);
    for (version, import, name) in [
        (2, "use crate::response::Public;", "Public::"),
        (3, "use crate::response::Public as State;", "State::"),
    ] {
        let text = format!("mod response;{import}fn main()->i32{{let value={name};return 0;}}");
        c.change(&path, version, json!([{"text":text}]));
        let result = completion_at(&mut c, &path, &text, name, name.len() as u64);
        assert_eq!(completion_labels(&result), ["Ready", "Waiting"]);
    }
    for (version, text, qualifier) in [
        (
            4,
            "mod response;fn main()->i32{let value=crate::response::Private::;return 0;}",
            "crate::response::Private::",
        ),
        (
            5,
            "mod response;fn main()->i32{let value=crate::response::Record::;return 0;}",
            "crate::response::Record::",
        ),
        (
            6,
            "mod response;use crate::response::Public::;fn main()->i32{return 0;}",
            "crate::response::Public::",
        ),
        (
            7,
            "mod response;use crate::response::Private as State;fn main()->i32{let value=State::;return 0;}",
            "State::",
        ),
        (
            8,
            "mod response;use crate::response::Public as State;enum State{Other}fn main()->i32{let value=State::;return 0;}",
            "State::",
        ),
    ] {
        c.change(&path, version, json!([{"text":text}]));
        let result = completion_at(&mut c, &path, text, qualifier, qualifier.len() as u64);
        assert!(completion_labels(&result).is_empty());
    }
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("src/main.ox")).unwrap(), disk);
    assert_eq!(
        fs::read_to_string(p.0.join("src/response.ox")).unwrap(),
        response
    );
    p.unchanged();
}

#[test]
fn qualified_completion_handles_import_holes_and_never_guesses_literal_or_member_paths() {
    let p = Project::new();
    let disk = "fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let text = "use crate::;fn answer()->i32{return 42;}fn main()->i32{return 1/0;}";
    c.open(&path, text);
    let imported = completion_at(&mut c, &path, text, "crate::;", 7);
    assert_eq!(completion_labels(&imported), ["answer", "main"]);
    let aliased = "use crate:: as chosen;fn answer()->i32{return 42;}fn main()->i32{return 1/0;}";
    c.change(&path, 2, json!([{"text":aliased}]));
    let names = completion_at(&mut c, &path, aliased, "crate::", 7);
    assert_eq!(completion_labels(&names), ["answer", "main"]);
    assert_eq!(
        names["items"][0]["textEdit"]["range"]["start"],
        names["items"][0]["textEdit"]["range"]["end"]
    );
    for (version, body, needle) in [
        (
            2,
            "fn answer()->i32{return 42;}fn main()->i32{//crate::\nreturn 0;}",
            "crate::",
        ),
        (
            3,
            "fn answer()->i32{return 42;}fn main()->i32{/*crate::*/return 0;}",
            "crate::",
        ),
        (
            4,
            "fn answer()->i32{return 42;}fn main()->i32{let x=\"crate::\";return 0;}",
            "crate::",
        ),
        (
            5,
            "fn answer()->i32{return 42;}fn main()->i32{return value::;}",
            "value::",
        ),
        (
            6,
            "fn answer()->i32{return 42;}fn main()->i32{return value.crate::;}",
            "crate::",
        ),
        (
            7,
            "fn answer()->i32{return 42;}fn main()->i32{return crate:::;}",
            "crate:::",
        ),
    ] {
        c.change(&path, version + 1, json!([{"text":body}]));
        assert_eq!(
            completion_at(&mut c, &path, body, needle, needle.len() as u64)["items"],
            json!([]),
            "{body}"
        );
    }
    for (version, declaration) in [(9, "use crate::as;"), (10, "use crate::as as chosen;")] {
        let text = format!("{declaration}fn as()->i32{{return 42;}}fn main()->i32{{return 0;}}");
        c.change(&path, version, json!([{"text":text}]));
        let candidates = completion_at(&mut c, &path, &text, "crate::as", 8);
        assert_eq!(completion_labels(&candidates), ["as"]);
        let range = &candidates["items"][0]["textEdit"]["range"];
        assert_eq!(
            range["end"]["character"].as_u64().unwrap()
                - range["start"]["character"].as_u64().unwrap(),
            2
        );
    }
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    all(
        windows,
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    )
))]
#[test]
fn qualified_completion_reads_unsaved_modules_nested_privacy_and_close_restores_disk() {
    let p = Project::new();
    let disk = "mod helper;fn main()->i32{return crate::helper::saved_answer();}";
    let helper_disk = "pub fn saved_answer()->i32{return 42;}fn secret()->i32{return 0;}pub struct Point{pub x:i32}pub enum Choice{A,B}pub mod nested;mod locked;";
    p.package("", "module_completion", "", disk);
    p.write("src/helper.ox", helper_disk);
    p.write(
        "src/helper/nested.ox",
        "pub fn nested_answer()->i32{return 42;}",
    );
    p.write(
        "src/helper/locked.ox",
        "pub fn locked_answer()->i32{return 0;}",
    );
    p.write(
        "src/unlinked.ox",
        "pub fn must_not_appear()->i32{return 0;}",
    );
    let main = p.uri("src/main.ox");
    let helper = p.uri("src/helper.ox");
    let text = "mod helper;fn main()->i32{return crate::helper::;}";
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&main, text);
    let first = completion_at(&mut c, &main, text, "crate::helper::", 15);
    assert_eq!(
        completion_labels(&first),
        ["Choice", "Point", "nested", "saved_answer"]
    );
    let updated = helper_disk.replace("saved_answer", "answer");
    c.open(&helper, &updated);
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "crate::helper::", 15)),
        ["Choice", "Point", "answer", "nested"]
    );
    let aliased = "mod helper;use crate::helper:: as chosen;fn main()->i32{return 0;}";
    c.change(&main, 2, json!([{"text":aliased}]));
    let candidates = completion_at(&mut c, &main, aliased, "crate::helper::", 15);
    assert_eq!(
        completion_labels(&candidates),
        ["Choice", "Point", "answer", "nested"]
    );
    assert_eq!(
        candidates["items"][0]["textEdit"]["range"]["start"],
        candidates["items"][0]["textEdit"]["range"]["end"]
    );
    let middle = "mod helper;fn main()->i32{return crate::help_suffix::answer();}";
    c.change(&main, 3, json!([{"text":middle}]));
    let result = completion_at(&mut c, &main, middle, "help_suffix", 4);
    assert_eq!(completion_labels(&result), ["helper"]);
    assert_eq!(result["items"][0]["kind"], 9);
    let nested = "mod helper;fn main()->i32{return crate::helper::nested::;}";
    c.change(&main, 4, json!([{"text":nested}]));
    assert_eq!(
        completion_labels(&completion_at(
            &mut c,
            &main,
            nested,
            "crate::helper::nested::",
            23
        )),
        ["nested_answer"]
    );
    let hidden = "mod helper;fn main()->i32{return crate::helper::locked::;}";
    c.change(&main, 5, json!([{"text":hidden}]));
    assert_eq!(
        completion_at(&mut c, &main, hidden, "crate::helper::locked::", 23)["items"],
        json!([])
    );
    let own = format!("{updated}pub fn probe()->i32{{return crate::helper::;}}");
    c.change(&helper, 2, json!([{"text":own}]));
    let own_names = completion_at(&mut c, &helper, &own, "crate::helper::", 15);
    assert!(completion_labels(&own_names).contains(&"secret"));
    assert!(completion_labels(&own_names).contains(&"locked"));
    c.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":helper}}),
    );
    c.barrier();
    c.change(&main, 6, json!([{"text":text}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "crate::helper::", 15)),
        ["Choice", "Point", "nested", "saved_answer"]
    );
    c.open(&helper, "pub fn as()->i32{return 42;}");
    for (version, declaration) in [
        (7, "mod helper;use crate::helper::as;"),
        (8, "mod helper;use crate::helper::as as chosen;"),
    ] {
        let text = format!("{declaration}fn main()->i32{{return 0;}}");
        c.change(&main, version, json!([{"text":text}]));
        let candidates = completion_at(&mut c, &main, &text, "crate::helper::as", 16);
        assert_eq!(completion_labels(&candidates), ["as"]);
        let range = &candidates["items"][0]["textEdit"]["range"];
        assert_eq!(
            range["end"]["character"].as_u64().unwrap()
                - range["start"]["character"].as_u64().unwrap(),
            2
        );
    }
    c.finish();
    assert_eq!(
        fs::read_to_string(p.0.join("src/helper.ox")).unwrap(),
        helper_disk
    );
    assert_eq!(fs::read_to_string(p.0.join("src/main.ox")).unwrap(), disk);
    p.unchanged();
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    all(
        windows,
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    )
))]
#[test]
fn qualified_completion_uses_only_direct_dependencies_and_preserves_the_saved_lock() {
    let p = Project::new();
    let disk = "use crate::math::saved_answer;fn main()->i32{return saved_answer();}";
    p.package("", "application", "[dependencies]\nmath=\"math\"\n", disk);
    p.write("math/oxid.toml","[project]\nname=\"math\"\nedition=\"typed-preview\"\nkind=\"lib\"\n[dependencies]\ninner=\"../inner\"\n");
    let saved = "pub fn saved_answer()->i32{return 42;}fn secret()->i32{return 0;}";
    p.write("math/src/lib.ox", saved);
    p.write(
        "inner/oxid.toml",
        "[project]\nname=\"inner\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
    );
    p.write(
        "inner/src/lib.ox",
        "pub fn transitive_answer()->i32{return 0;}",
    );
    let locked = p.command().arg("lock").output().unwrap();
    assert!(locked.status.success(), "{locked:?}");
    let lock = fs::read(p.0.join("oxid.lock")).unwrap();
    let main = p.uri("src/main.ox");
    let library = p.uri("math/src/lib.ox");
    let text = "use crate::math::;fn main()->i32{return 1/0;}";
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&main, text);
    c.open(
        &library,
        "pub fn answer()->i32{return 42;}fn secret()->i32{return 0;}",
    );
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "crate::math::", 13)),
        ["answer"]
    );
    let aliased = "use crate::math:: as chosen;fn main()->i32{return 1/0;}";
    c.change(&main, 2, json!([{"text":aliased}]));
    let candidates = completion_at(&mut c, &main, aliased, "crate::math::", 13);
    assert_eq!(completion_labels(&candidates), ["answer"]);
    assert_eq!(
        candidates["items"][0]["textEdit"]["range"]["start"],
        candidates["items"][0]["textEdit"]["range"]["end"]
    );
    let root = "fn main()->i32{return crate::;}";
    c.change(&main, 3, json!([{"text":root}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, root, "crate::", 7)),
        ["main", "math"]
    );
    let transitive = "fn main()->i32{return crate::inner::;}";
    c.change(&main, 4, json!([{"text":transitive}]));
    assert_eq!(
        completion_at(&mut c, &main, transitive, "crate::inner::", 14)["items"],
        json!([])
    );
    c.finish();
    assert_eq!(fs::read(p.0.join("oxid.lock")).unwrap(), lock);
    assert_eq!(
        fs::read_to_string(p.0.join("math/src/lib.ox")).unwrap(),
        saved
    );
    assert_eq!(fs::read_to_string(p.0.join("src/main.ox")).unwrap(), disk);
    assert!(!p.0.join(".oxid").exists());
    assert!(!p.0.join("download-cache").exists());
}

#[test]
fn qualified_completion_does_not_instantiate_generic_copy_or_vector_bodies() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let text = "use alloc::vec::new;#[derive(Copy)]struct Point{x:i32}fn generic<T>(value:T)->T{return value;}fn answer()->i32{return missing+1/0;}fn main()->i32{let values=new::<Point>();return crate::;}";
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&path, text);
    assert_eq!(
        completion_labels(&completion_at(&mut c, &path, text, "crate::", 7)),
        ["Point", "answer", "generic", "main"]
    );
    c.change(&path,2,json!([{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":0}},"text":""}]));
    let result = c.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":path},"position":position_at(text,"crate::")}),
    );
    assert_eq!(result["error"]["code"], -32803);
    c.change(&path, 3, json!([{"text":text}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &path, text, "crate::", 7)),
        ["Point", "answer", "generic", "main"]
    );
    c.finish();
    p.unchanged();
}

#[test]
fn qualified_completion_refuses_declaration_conflicts_before_publication() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    for (index, (declarations, expected)) in [
        ("struct bool{}", "scalar type names cannot be redeclared"),
        ("enum i32{A}", "scalar type names cannot be redeclared"),
        (
            "fn duplicate()->i32{return 1;}fn duplicate()->i32{return 2;}",
            "duplicate binding",
        ),
        ("struct Same{}enum Same{A}", "duplicate binding"),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("{declarations}fn main()->i32{{return crate::;}}");
        if index == 0 {
            c.open(&path, &text);
        } else {
            c.change(&path, (index + 1) as i32, json!([{"text":text}]));
        }
        let mut position = position_at(&text, "crate::");
        position["character"] = json!(position["character"].as_u64().unwrap() + 7);
        let response = c.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":path},"position":position}),
        );
        assert_eq!(response["error"]["code"], -32803, "{response}");
        assert!(response.get("result").is_none(), "{response}");
        assert!(
            response["error"]["message"]
                .as_str()
                .unwrap()
                .contains(expected),
            "{response}"
        );
    }
    c.finish();
    p.unchanged();
}

#[test]
fn qualified_completion_preserves_both_result_limits_and_recovers_with_a_longer_prefix() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut declarations = String::new();
    for i in 0..4097 {
        declarations.push_str(&format!("fn item{i:04}()->i32{{return 0;}}"));
    }
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let text = format!("{declarations}fn main()->i32{{return crate::item4096();}}");
    c.open(&path, &text);
    let narrow = completion_at(&mut c, &path, &text, "item4096();", 8);
    assert_eq!(completion_labels(&narrow), ["item4096"]);
    let mut pos = position_at(&text, "item4096();");
    pos["character"] = json!(pos["character"].as_u64().unwrap() + 4);
    let broad = c.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":path},"position":pos}),
    );
    assert_eq!(broad["error"]["code"], -32803);
    assert!(broad.get("result").is_none());
    assert!(broad["error"]["message"]
        .as_str()
        .unwrap()
        .contains("completion candidates"));
    let text = format!(
        "{}fn main()->i32{{return crate::item0599();}}",
        declarations[..declarations.find("fn item0600").unwrap()].to_owned()
    );
    c.change(&path, 2, json!([{"text":text}]));
    let truncated = completion_at(&mut c, &path, &text, "item0599();", 4);
    assert_eq!(truncated["isIncomplete"], true);
    assert_eq!(truncated["items"].as_array().unwrap().len(), 512);
    assert_eq!(
        completion_labels(&completion_at(&mut c, &path, &text, "item0599();", 8)),
        ["item0599"]
    );
    c.finish();
    p.unchanged();
}

#[test]
fn float_method_completion_tracks_width_prefix_and_existing_calls_in_open_buffers() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let text = "fn root(input:f32)->f32{\r\n/*🦀*/return input.sq_suffix;}";
    c.open(&path, text);
    let result = completion_at(&mut c, &path, text, "sq_suffix", 2);
    assert_eq!(completion_labels(&result), ["sqrt"]);
    let start = position_at(text, "sq_suffix");
    let end = json!({"line":start["line"],"character":start["character"].as_u64().unwrap()+9});
    assert_eq!(
        result["items"][0],
        json!({"label":"sqrt","kind":2,"detail":"sqrt() -> f32","textEdit":{"range":{"start":start,"end":end},"newText":"sqrt()"}})
    );
    for (version, text, detail) in [
        (
            2,
            "fn root(input:f64)->f64{return input.",
            "to_bits() -> u64",
        ),
        (
            3,
            "fn root()->f32{let input:f32=-1.0e-1f32;return input.;}",
            "to_bits() -> u32",
        ),
        (
            4,
            "fn root()->f64{let mut input=2.0;return input.;}",
            "to_bits() -> u64",
        ),
        (
            5,
            "fn root()->f32{let input=4f32;let x=input.;}",
            "to_bits() -> u32",
        ),
    ] {
        c.change(&path, version, json!([{"text":text}]));
        let result = completion_at(&mut c, &path, text, "input.", 6);
        assert_eq!(
            completion_labels(&result),
            ["sqrt", "to_bits", "to_f32", "to_f64"],
            "{text}"
        );
        assert_eq!(result["items"][1]["detail"], detail);
        for item in result["items"].as_array().unwrap() {
            assert_eq!(item["kind"], 2);
            assert_eq!(
                item["textEdit"]["newText"],
                format!("{}()", item["label"].as_str().unwrap())
            );
        }
    }
    for (version, suffix) in [(6, "()"), (7, " /* keep */ ()"), (8, "\r\n(")] {
        let text = format!("fn bits(input:f64)->u64{{return input.to_b{suffix};}}");
        c.change(&path, version, json!([{"text":text}]));
        let result = completion_at(&mut c, &path, &text, "to_b", 4);
        assert_eq!(completion_labels(&result), ["to_bits"]);
        assert_eq!(result["items"][0]["textEdit"]["newText"], "to_bits");
    }
    c.finish();
    p.unchanged();
}

#[test]
fn float_method_completion_checks_each_visible_projection_and_pending_type_edits() {
    let p = Project::new();
    let text="mod model;fn root(row:&crate::model::Row)->f32{return row.data.x.;}fn main()->i32{return 0;}";
    p.package("", "methods", "", text);
    let saved = "pub struct Row{pub data:Data}pub struct Data{pub x:f32}";
    p.write("src/model.ox", saved);
    let main = p.uri("src/main.ox");
    let model = p.uri("src/model.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&main, text);
    let methods = |c: &mut Client| completion_at(c, &main, text, "row.data.x.", 11);
    assert_eq!(methods(&mut c)["items"][0]["detail"], "sqrt() -> f32");
    c.open(&model, &saved.replace("f32", "f64"));
    assert_eq!(methods(&mut c)["items"][0]["detail"], "sqrt() -> f64");
    for (version, edit) in [
        (2, saved.replace("pub data", "data")),
        (3, saved.replace("pub x", "x")),
        (4, saved.replace("f32", "bool")),
    ] {
        c.change(&model, version, json!([{"text":edit}]));
        assert_eq!(methods(&mut c)["items"], json!([]), "{edit}");
    }
    // A reference in a record declaration is rejected during source loading.
    c.change(&model, 5, json!([{"text":saved.replace("f32","&f32")}]));
    let mut cursor = position_at(text, "row.data.x.");
    cursor["character"] = json!(cursor["character"].as_u64().unwrap() + 11);
    let invalid = c.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":main},"position":cursor}),
    );
    assert_eq!(invalid["error"]["code"], -32803);
    assert!(invalid.get("result").is_none());
    c.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":model}}),
    );
    assert_eq!(methods(&mut c)["items"][0]["detail"], "sqrt() -> f32");
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("src/model.ox")).unwrap(), saved);
    p.unchanged();
}

#[test]
fn float_method_completion_rejects_ambiguous_or_non_scalar_bindings() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    for (index, text) in [
        "fn f(input:&f64)->f64{return input.;}",
        "fn f(input:&mut f32)->f32{return input.;}",
        "fn f(input:f32)->f32{let input=2.0;return input.;}",
        "fn f(input:f32)->f32{let copy=input;return input.;}",
        "fn f()->f64{let input:f64=1f32;return input.;}",
        "fn f()->f64{let input:f64=3;return input.;}",
        "fn f()->f64{let input=3e+;return input.;}",
        "fn f()->f64{let input=2.0 + 1.0;return input.;}",
        "fn f()->f64{let input=1.0f64tail;return input.;}",
        "fn f()->f64{let input=1.0;return input.unknown.;}",
        "fn f()->f64{let input=1.0;/*input.*/return 0.0;}",
    ]
    .into_iter()
    .enumerate()
    {
        if index == 0 {
            c.open(&path, text);
        } else {
            c.change(&path, (index + 1) as i32, json!([{"text":text}]));
        }
        let needle = if text.contains("unknown") {
            "input.unknown."
        } else {
            "input."
        };
        assert_eq!(
            completion_at(&mut c, &path, text, needle, needle.len() as u64)["items"],
            json!([]),
            "{text}"
        );
    }
    c.finish();
    p.unchanged();
}

#[test]
fn record_field_completion_uses_unsaved_bindings_and_exact_utf16_replacements() {
    let p = Project::new();
    let disk = "fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let prefix =
        "struct Point{value:i32,other:bool}\r\nfn unrelated<T>(x:T)->T{return missing;}\r\n";
    let text = format!("{prefix}fn main()->i32{{/*🦀*/let point:crate::Point=Point{{value:1,other:true}};return point.va_suffix;}}");
    c.open(&path, &text);
    let result = completion_at(&mut c, &path, &text, "va_suffix", 2);
    assert_eq!(completion_labels(&result), ["value"]);
    assert_eq!(result["items"][0]["kind"], 5);
    assert_eq!(result["items"][0]["detail"], "record field");
    let start = position_at(&text, "va_suffix");
    let end = json!({"line":start["line"],"character":start["character"].as_u64().unwrap()+9});
    assert_eq!(
        result["items"][0]["textEdit"],
        json!({"range":{"start":start,"end":end},"newText":"value"})
    );
    for (version, ty) in [(2, "Point"), (3, "&Point"), (4, "&mut crate::Point")] {
        let text = format!("{prefix}fn inspect(point:{ty})->i32{{return point.");
        c.change(&path, version, json!([{"text":text}]));
        let result = completion_at(&mut c, &path, &text, "point.", 6);
        assert_eq!(completion_labels(&result), ["other", "value"]);
        let caret = json!({"line":text.bytes().filter(|byte|*byte==b'\n').count(),"character":text.rsplit('\n').next().unwrap().encode_utf16().count()});
        for item in result["items"].as_array().unwrap() {
            assert_eq!(
                item["textEdit"]["range"],
                json!({"start":caret,"end":caret})
            );
        }
    }
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
}

#[test]
fn record_field_completion_checks_explicit_scalar_arguments_and_constructor_types() {
    let p = Project::new();
    let disk = "fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let model = "struct Pair<T: Copy, U>{left:T,right:U}";
    for (index, (body, expected)) in [
        ("fn read(point:Pair<i32,bool>)->i32{return point.;}", true),
        ("fn read(point:&mut crate::Pair<char,f32>)->i32{return point.;}", true),
        ("fn read(point:&Pair<i128, usize>)->i32{return point.;}", true),
        ("fn main()->i32{let point=Pair::<i32,bool>{left:1,right:true};return point.;}", true),
        ("fn main()->i32{let point:Pair<i32, bool> = crate::Pair::<i32,/*📦*/bool>{left:1,right:true};return point.;}", true),
        ("fn main()->i32{let point:Pair<i32, bool> = Pair::<bool,i32>{left:true,right:1};return point.;}", false),
        ("fn main()->i32{let point=Pair::<i32,bool>{left:1};return point.;}", false),
        ("fn main()->i32{let point=Pair::<i32,Missing>{left:1,right:0};return point.;}", false),
        ("fn main()->i32{let point=Pair::<i32,,bool>{left:1,right:true};return point.;}", false),
        ("fn main()->i32{let point=Pair<i32,bool>{left:1,right:true};return point.;}", false),
        ("fn read(point:Pair<i32>)->i32{return point.;}", false),
        ("fn read(point:Pair<Pair<i32,bool>,i32>)->i32{return point.;}", false),
        ("fn read(point:Pair<i32,bool>)->i32{let moved=point;return point.;}", false),
    ].into_iter().enumerate() {
        let text = format!("{model}{body}");
        if index == 0 {
            c.open(&path, &text);
        } else {
            c.change(&path, index as i32+1, json!([{"text":text}]));
        }
        let response = completion_at(&mut c, &path, &text, "point.", 6);
        let labels = completion_labels(&response);
        if expected {
            assert_eq!(labels, ["left", "right"], "{text}");
        } else {
            assert!(labels.is_empty(), "{text}: {response}");
        }
    }
    let duplicate =
        "struct Pair<T:Copy,T>{left:T,right:T}fn read(point:Pair<i32,bool>)->i32{return point.;}";
    c.change(&path, 30, json!([{"text":duplicate}]));
    assert_eq!(
        completion_at(&mut c, &path, duplicate, "point.", 6)["items"],
        json!([])
    );
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
}

#[test]
fn nested_field_completion_follows_only_visible_declared_types_and_replaces_the_whole_name() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let model =
        "struct Point<T>{value:T,other:bool}struct Place{point:Point<i32>}struct Row{place:Place}";
    let text = format!("{model}fn main()->i32{{let row=Row{{place:Place{{point:Point::<i32>{{value:42,other:true}}}}}};/*🦀*/return row.place.point.va_old;}}");
    c.open(&path, &text);
    let items = completion_at(&mut c, &path, &text, "va_old", 2);
    assert_eq!(completion_labels(&items), ["value"]);
    assert_eq!(items["items"][0]["textEdit"]["newText"], "value");
    let start = position_at(&text, "va_old");
    let mut end = start.clone();
    end["character"] = json!(start["character"].as_u64().unwrap() + 6);
    assert_eq!(
        items["items"][0]["textEdit"]["range"],
        json!({"start":start,"end":end})
    );
    let text = format!("{model}fn read(row:&mut Row)->i32{{return row /*note*/ . place . point.");
    c.change(&path, 2, json!([{"text":text}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &path, &text, "point.", 6)),
        ["other", "value"]
    );
    for (index, body) in [
        "fn read(row:Row)->i32{let moved=row;return row.place.point.;}",
        "fn read(row:Row)->i32{return row.absent.point.;}",
        "fn read(row:Row)->i32{return row.place.point.value.;}",
        "fn read(row:Row)->i32{return make().place.point.;}",
        "fn read(row:Row)->i32{return row[0].place.point.;}",
        "fn read(row:Row)->i32{return row..place.point.;}",
        "fn read(row:Row)->i32{return row.place.missing.;}",
        "fn main()->i32{let row=Row{};return row.place.point.;}",
        "fn main()->i32{let row:Place=Row{place:unknown};return row.place.point.;}",
        "struct Generic<Place>{inner:Place}fn read(row:Generic<i32>)->i32{return row.inner.;}",
    ]
    .into_iter()
    .enumerate()
    {
        let bad = format!("{model}{body}");
        c.change(&path, (index + 3) as i32, json!([{"text":bad}]));
        assert_eq!(
            completion_at(&mut c, &path, &bad, ".;", 1)["items"],
            json!([]),
            "{body}"
        );
    }
    c.finish();
    p.unchanged();
}

#[test]
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    all(target_os = "windows", target_arch = "x86_64")
))]
fn nested_field_completion_resolves_aliases_in_the_declaring_module_and_checks_each_hop() {
    let p = Project::new();
    let text = "mod model;mod geo;struct Alias{wrong:i32}fn read(row:&crate::model::Row)->i32{return row.point.;}fn main()->i32{return 0;}";
    p.package("", "fields", "", text);
    let saved = "use crate::geo::Point as Alias;pub struct Row{pub point:Alias}";
    p.write("src/model.ox", saved);
    p.write("src/geo.ox", "pub struct Point{pub x:i32,secret:i32}");
    let main = p.uri("src/main.ox");
    let model = p.uri("src/model.ox");
    let geo = p.uri("src/geo.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&main, text);
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "point.", 6)),
        ["x"]
    );
    c.open(&geo, "pub struct Point{pub changed:i32,secret:i32}");
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "point.", 6)),
        ["changed"]
    );
    c.open(
        &model,
        "use crate::geo::Point as Alias;pub struct Row{point:Alias}",
    );
    assert_eq!(
        completion_at(&mut c, &main, text, "point.", 6)["items"],
        json!([])
    );
    for (index, decl) in [
        "struct Local{pub secret:i32}pub struct Row{pub point:Local}",
        "pub struct Row{pub point:Alias}",
        "pub struct Row{pub point:i32}",
    ]
    .into_iter()
    .enumerate()
    {
        c.change(&model, (index + 2) as i32, json!([{"text":decl}]));
        assert_eq!(
            completion_at(&mut c, &main, text, "point.", 6)["items"],
            json!([]),
            "{decl}"
        );
    }
    c.change(
        &model,
        5,
        json!([{"text":"pub struct Row{pub point:crate::geo::Point}"}]),
    );
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "point.", 6)),
        ["changed"]
    );
    c.finish();
    p.unchanged();
}

#[test]
fn record_field_completion_never_falls_back_to_lexical_names_for_unsupported_receivers() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    for (index, body) in [
        "return point.;",
        "let point=1;return point.;",
        "let point=Point{value:1};let moved=point;return point.;",
        "let point=Point{value:1};consume(point);return point.;",
        "let point=Point{value:1};if true{return 0;}return point.;",
        "if true{let point=Point{value:1};return point.;}",
        "let point=Point{value:1};let point=Point{value:2};return point.;",
        "let point:Other=Point{value:1};return point.;",
        "let point=Point{value:1};return container.point.;",
        "let point=Point{value:1};return make().point.;",
        "let point=Point{value:1};/*point.*/return 0;",
        "let point=Point{value:1};let text=\"point.\";return 0;",
        "let point=Point{value:1};return point.雪;",
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("struct Point{{value:i32}}struct Other{{value:i32}}fn value()->i32{{return 0;}}fn main()->i32{{{body}}}");
        if index == 0 {
            c.open(&path, &text);
        } else {
            c.change(&path, (index + 1) as i32, json!([{"text":text}]));
        }
        assert_eq!(
            completion_at(&mut c, &path, &text, "point.", 6)["items"],
            json!([]),
            "{text}"
        );
    }
    for (version, text) in [
        (
            20,
            "struct Point<T>{value:T}fn inspect(point:Point<i32, bool>)->i32{return point.;}",
        ),
        (
            21,
            "struct Point{value:i32}fn inspect<Point>(point:Point)->i32{return point.;}",
        ),
        (
            22,
            "struct Point{value:i32}fn inspect(point:&[i32])->i32{return point.;}",
        ),
    ] {
        c.change(&path, version, json!([{"text":text}]));
        assert_eq!(
            completion_at(&mut c, &path, text, "point.", 6)["items"],
            json!([])
        );
    }
    c.finish();
    p.unchanged();
}

#[test]
fn record_field_completion_respects_module_visibility_and_did_close_restores_saved_fields() {
    let p = Project::new();
    let text = "mod model;fn inspect(point:&crate::model::Point)->i32{return point.;}fn main()->i32{return 0;}";
    p.package("", "fields", "", text);
    let saved = "pub struct Point{pub saved:i32,secret:i32}pub mod inside;mod hidden;";
    p.write("src/model.ox", saved);
    let inside = "pub fn inspect(point:&crate::model::Point)->i32{return point.;}";
    p.write("src/model/inside.ox", inside);
    p.write("src/model/hidden.ox", "pub struct Point{pub hidden:i32}");
    let main = p.uri("src/main.ox");
    let model = p.uri("src/model.ox");
    let child = p.uri("src/model/inside.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&main, text);
    let supported = cfg!(any(
        target_os = "linux",
        target_os = "macos",
        all(
            target_os = "windows",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        )
    ));
    if !supported {
        let mut position = position_at(text, "point.");
        position["character"] = json!(position["character"].as_u64().unwrap() + 6);
        let response = c.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":main},"position":position}),
        );
        assert_eq!(response["error"]["code"], -32803);
        assert!(response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("source policy"));
        assert!(response.get("result").is_none());
        c.finish();
        p.unchanged();
        return;
    }
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "point.", 6)),
        ["saved"]
    );
    c.open(
        &model,
        "pub struct Point{pub unsaved:i32,secret:i32}pub mod inside;mod hidden;",
    );
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "point.", 6)),
        ["unsaved"]
    );
    c.open(&child, inside);
    assert_eq!(
        completion_labels(&completion_at(&mut c, &child, inside, "point.", 6)),
        ["secret", "unsaved"]
    );
    let generic = "mod model;fn inspect(point:&crate::model::Point<i32>)->i32{return point.;}fn main()->i32{return 0;}";
    c.change(&main, 2, json!([{"text":generic}]));
    assert_eq!(
        completion_at(&mut c, &main, generic, "point.", 6)["items"],
        json!([])
    );
    c.change(&model, 2, json!([{"text":"pub struct Point<T>{pub coordinate:T,secret:i32}pub mod inside;mod hidden;"}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, generic, "point.", 6)),
        ["coordinate"]
    );
    let generic_child = "pub fn inspect(point:&crate::model::Point<i32>)->i32{return point.;}";
    c.change(&child, 2, json!([{"text":generic_child}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &child, generic_child, "point.", 6)),
        ["coordinate", "secret"]
    );
    let hidden = "mod model;fn inspect(point:&crate::model::hidden::Point)->i32{return point.;}fn main()->i32{return 0;}";
    c.change(&main, 3, json!([{"text":hidden}]));
    assert_eq!(
        completion_at(&mut c, &main, hidden, "point.", 6)["items"],
        json!([])
    );
    c.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":model}}),
    );
    c.barrier();
    c.change(&main, 4, json!([{"text":text}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, text, "point.", 6)),
        ["saved"]
    );
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("src/model.ox")).unwrap(), saved);
    p.unchanged();
}

#[test]
fn record_field_completion_resolves_imports_in_the_direct_dependency() {
    let p = Project::new();
    let text = "struct Point{wrong:i32}fn inspect(point:&crate::library::Point)->i32{return point.;}fn main()->i32{return 0;}";
    p.package(
        "",
        "application",
        "[dependencies]\nlibrary=\"library\"\n",
        text,
    );
    p.write(
        "library/oxid.toml",
        "[project]\nname=\"library\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
    );
    p.write(
        "library/src/lib.ox",
        "pub struct Point{pub correct:i32,secret:i32}",
    );
    let path = p.uri("src/main.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, text);
    // Direct dependencies exercise package admission and retained editor overlays.
    if !cfg!(any(
        target_os = "linux",
        target_os = "macos",
        all(
            windows,
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        )
    )) {
        let mut position = position_at(text, "point.");
        position["character"] = json!(position["character"].as_u64().unwrap() + 6);
        let response = c.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":path},"position":position}),
        );
        assert_eq!(response["error"]["code"], -32803);
        assert!(response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("source policy"));
        assert!(response.get("result").is_none());
    } else {
        assert_eq!(
            completion_labels(&completion_at(&mut c, &path, text, "point.", 6)),
            ["correct"]
        );
        for (version, imported) in [
            (2, "use crate::library::Point;fn inspect(point:&Point)->i32{return point.;}fn main()->i32{return 0;}"),
            (3, "use crate::library::Point as Remote;fn inspect(point:&Remote)->i32{return point.;}fn main()->i32{return 0;}"),
        ] {
            c.change(&path, version, json!([{"text":imported}]));
            assert_eq!(
                completion_labels(&completion_at(&mut c, &path, imported, "point.", 6)),
                ["correct"]
            );
        }
        let remote = p.uri("library/src/lib.ox");
        c.open(&remote, "pub struct Point{pub correct:i32,secret:i32}pub struct Data<T:Copy>{pub visible:T,hidden:i32}");
        let imported = "use crate::library::Data as Remote;fn inspect(point:&Remote<u32>)->i32{return point.;}fn main()->i32{return 0;}";
        c.change(&path, 4, json!([{"text":imported}]));
        assert_eq!(
            completion_labels(&completion_at(&mut c, &path, imported, "point.", 6)),
            ["visible"]
        );
        let ambiguous = "use crate::library::Point;struct Point{wrong:i32}fn inspect(point:&Point)->i32{return point.;}fn main()->i32{return 0;}";
        c.change(&path, 5, json!([{"text":ambiguous}]));
        assert!(
            completion_labels(&completion_at(&mut c, &path, ambiguous, "point.", 6)).is_empty()
        );
    }
    c.finish();
    p.unchanged();
}

#[test]
fn record_field_completion_does_not_union_conflicting_shared_source_entry_graphs() {
    let p = Project::new();
    p.package(
        "",
        "entry_fields",
        "[tests]\nsmoke=\"src/smoke.ox\"\n",
        "mod shared;struct Point{from_application:i32}fn main()->i32{return 0;}",
    );
    p.write(
        "src/smoke.ox",
        "mod shared;struct Point{from_test:i32}fn main()->i32{return 0;}",
    );
    let text = "fn inspect(point:&crate::Point)->i32{return point.;}";
    p.write("src/shared.ox", text);
    let path = p.uri("src/shared.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&path, text);
    let mut position = position_at(text, "point.");
    position["character"] = json!(position["character"].as_u64().unwrap() + 6);
    let response = c.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":path},"position":position}),
    );
    if cfg!(any(
        target_os = "linux",
        target_os = "macos",
        all(
            target_os = "windows",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        )
    )) {
        assert!(response.get("error").is_none(), "{response}");
        assert_eq!(response["result"]["items"], json!([]));
        assert_eq!(response["result"]["isIncomplete"], false);
    } else {
        assert_eq!(response["error"]["code"], -32803);
        assert!(response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("source policy"));
    }
    c.finish();
    p.unchanged();
}

#[test]
fn record_field_completion_preserves_candidate_and_result_limits() {
    let p = Project::new();
    p.write("main.ox", "fn main()->i32{return 0;}");
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let source = |count: usize, suffix: &str| {
        let fields: String = (0..count)
            .map(|index| format!("field{index:04}:i32,"))
            .collect();
        format!("struct Point{{{fields}}}fn inspect(point:&Point)->i32{{return point.{suffix};}}")
    };
    let text = source(600, "");
    c.open(&path, &text);
    let result = completion_at(&mut c, &path, &text, "point.", 6);
    assert_eq!(result["items"].as_array().unwrap().len(), 512);
    assert_eq!(result["isIncomplete"], true);
    assert_eq!(result["items"][0]["label"], "field0000");
    assert_eq!(result["items"][511]["label"], "field0511");
    let text = source(4097, "");
    c.change(&path, 2, json!([{"text":text}]));
    let mut position = position_at(&text, "point.");
    position["character"] = json!(position["character"].as_u64().unwrap() + 6);
    let error = c.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":path},"position":position}),
    );
    assert_eq!(error["error"]["code"], -32803);
    assert!(error["error"]["message"]
        .as_str()
        .unwrap()
        .contains("too many completion candidates"));
    assert!(error.get("result").is_none());
    let text = source(4097, "field409_suffix");
    c.change(&path, 3, json!([{"text":text}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &path, &text, "field409_suffix", 8)),
        [
            "field4090",
            "field4091",
            "field4092",
            "field4093",
            "field4094",
            "field4095",
            "field4096"
        ]
    );
    c.finish();
    p.unchanged();
}

#[test]
fn match_call_navigation_tracks_the_callee_argument_pattern_and_payload() {
    let p = Project::new();
    let text = r#"enum Reading { Miss, Hit(i32) }
fn measure(value: i32) -> Reading { return Reading::Hit(value); }
fn main() -> i32 {
    let sample = 42;
    match measure(sample) {
        Reading::Hit(amount) => { return amount; },
        Reading::Miss => { return 0; },
    }
}"#;
    p.write("main.ox", text);
    let uri = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    c.open(&uri, text);
    c.clean(&uri);
    for (needle, declaration, width) in [
        ("measure(sample)", "measure(value:", 7),
        ("sample)", "sample =", 6),
        ("Hit(amount)", "Hit(i32)", 3),
        ("amount;", "amount)", 6),
    ] {
        let result = c.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":uri},"position":position_at(text,needle)}),
        );
        let start = position_at(text, declaration);
        let mut end = start.clone();
        end["character"] = json!(start["character"].as_u64().unwrap() + width);
        assert_eq!(
            result["result"],
            json!([{"uri":uri,"range":{"start":start,"end":end}}]),
            "{needle}: {result}"
        );
    }
    c.finish();
    p.unchanged();
}

#[test]
fn call_result_completion_uses_borrowed_fields_and_direct_return_types() {
    let p = Project::new();
    let disk = "fn main()->i32{return 0;}";
    p.write("main.ox", disk);
    let path = p.uri("main.ox");
    let mut c = Client::spawn(&p, true);
    c.initialize(&p);
    let model = "struct Point{x:i32,y:i32}struct Pair{left:Point,right:Point}
fn first(p:&Pair)->&Point{return &p.left;}
fn second(p:&mut Pair)->&mut Point{return &mut p.right;}
fn make(x:i32,y:i32)->Point{return Point{x:x,y:y};}
struct Cup<T>{value:T}
fn get()->Cup<i32>{return Cup::<i32>{value:12};}
fn unit()->f64{return 1.0;}
fn next(x:i32)->i32{return x+1;}";
    for (i, (body, word, prefix, expected)) in [
        (
            "fn f(p:&Pair)->i32{let q=first(&*p);return q.;}",
            "q.",
            2,
            &["x", "y"][..],
        ),
        (
            "fn f(p:&mut Pair)->(){let q=second(&mut *p);q.x=2;return;}",
            "q.x",
            2,
            &["x", "y"],
        ),
        (
            "fn f(p:Pair)->i32{let q=first(&p);/*🦀*/return q.x_old;}",
            "x_old",
            1,
            &["x"],
        ),
        (
            "fn f(p:&mut Pair)->&mut Point{return &mut p.;}",
            "p.;",
            2,
            &["left", "right"],
        ),
        (
            "fn f(p:&Pair)->&Point{return &*p.;}",
            "p.;",
            2,
            &["left", "right"],
        ),
        (
            "fn f()->i32{let q=make(next(1),next(next(2)));return q.;}",
            "q.",
            2,
            &["x", "y"],
        ),
        (
            "fn f()->i32{let mut q=crate::make(1,2);q.;}",
            "q.",
            2,
            &["x", "y"],
        ),
        (
            "fn f()->i32{let q:crate::Point=make(1,2);return q.;}",
            "q.",
            2,
            &["x", "y"],
        ),
        (
            "fn f()->i32{let q:Cup<i32> = get();return q.;}",
            "q.",
            2,
            &["value"],
        ),
        (
            "fn f()->f64{let q:f64=unit();return q.sq;}",
            "q.sq",
            4,
            &["sqrt"],
        ),
        (
            "fn f()->f64{let q=unit();return q.sq;}",
            "q.sq",
            4,
            &["sqrt"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("{model}{body}");
        if i == 0 {
            c.open(&path, &text);
        } else {
            c.change(&path, (i + 1) as i32, json!([{"text":text}]));
        }
        let result = completion_at(&mut c, &path, &text, word, prefix);
        assert_eq!(completion_labels(&result), expected, "{text}");
        if word == "x_old" {
            let start = position_at(&text, word);
            let mut end = start.clone();
            end["character"] = json!(end["character"].as_u64().unwrap() + 5);
            assert_eq!(
                result["items"][0]["textEdit"]["range"],
                json!({"start":start,"end":end})
            );
        }
        if word == "q.sq" {
            assert_eq!(result["items"][0]["detail"], "sqrt() -> f64");
        }
    }
    for (i, body) in [
        "let q:Pair=make(1,2);",
        "let q:Point=first(&p);",
        "let q:Point<f32> =make(1,2);",
        "let q:Cup<bool> =get();",
        "let q:f32=unit();",
        "let q=missing(&p);",
        "let q=first(p);",
        "let q=first(&mut p);",
        "let q=second(&p);",
        "let q=first(&p.left);",
        "let mut q=first(&p);",
        "let q=first(&p)+first(&p);",
        "let q=make(1);",
        "let q=make(1,2,3);",
        "let q=make(1,,2);",
        "let q=make(1,2).x;",
        "let q=make(1,2);let moved=q;",
        "let q=unit(42);",
        "let q=next(42);",
        "let q=make(1,2);let q=make(3,4);",
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("{model}fn inspect(p:Pair)->i32{{{body}return q.;}}");
        c.change(&path, (i + 20) as i32, json!([{"text":text}]));
        let result = completion_at(&mut c, &path, &text, "q.;", 2);
        assert_eq!(result["items"], json!([]), "{body}");
    }
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("main.ox")).unwrap(), disk);
    p.unchanged();
}

#[test]
fn call_result_completion_resolves_aliases_in_both_files_and_limits_visibility() {
    let p = Project::new();
    let text = "mod api;mod data;use crate::api::find as get;
struct Point{unrelated:i32}
fn inspect(row:&crate::api::Row)->i32{let q=get(&*row);return q.;}
fn main()->i32{return 0;}";
    p.package("", "parcels", "", text);
    let api = "use crate::data::Point as Position;
pub struct Row{cell:Position}
pub fn find(row:&Row)->&Position{return &row.cell;}";
    let data = "pub struct Point{pub weight:i32,secret:i32}";
    p.write("src/api.ox", api);
    p.write("src/data.ox", data);
    let main = p.uri("src/main.ox");
    let api_uri = p.uri("src/api.ox");
    let data_uri = p.uri("src/data.ox");
    let mut c = Client::spawn(&p, false);
    c.initialize(&p);
    c.open(&main, text);
    let labels = |c: &mut Client| {
        completion_labels(&completion_at(c, &main, text, "q.", 2))
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(&mut c), ["weight"]);
    c.open(&data_uri, &data.replace("weight", "adjusted"));
    assert_eq!(labels(&mut c), ["adjusted"]);
    c.open(&api_uri, &api.replace("pub fn find", "fn find"));
    assert!(labels(&mut c).is_empty());
    c.change(&api_uri, 2, json!([{"text":api}]));
    c.change(
        &data_uri,
        2,
        json!([{"text":data.replace("pub struct","struct")}]),
    );
    assert!(labels(&mut c).is_empty());
    c.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":data_uri}}),
    );
    assert_eq!(labels(&mut c), ["weight"]);
    let qualified = text.replace("get(&*row)", "crate::api::find(&*row)");
    c.change(&main, 2, json!([{"text":qualified}]));
    assert_eq!(
        completion_labels(&completion_at(&mut c, &main, &qualified, "q.", 2)),
        ["weight"]
    );
    c.finish();
    assert_eq!(fs::read_to_string(p.0.join("src/data.ox")).unwrap(), data);
    p.unchanged();
}
