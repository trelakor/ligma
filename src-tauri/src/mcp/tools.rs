//! The tools AI tools get, and which file a call is for. Few and general,
//! as many clients put every tool's description in front of the AI model
//! in every session

use serde_json::{json, Map, Value};
use tauri::AppHandle;

use super::guides;
use super::tasks::{self, Caller};
use crate::tabs::FileTab;

const TYPES: [&str; 4] = ["variables", "styles", "components", "effects"];

/// The changes `edit` takes, which edit.js reads
const EDIT: &str = r##"Makes changes in a file, in order: all of them, or none if one fails. Each is one of:
{"op":"create","type":"FRAME","parent":id,"index":0,"as":"card",...props,"children":[{"type":"TEXT",...}]}. Types: FRAME, RECTANGLE, ELLIPSE, LINE, TEXT, SECTION, COMPONENT, INSTANCE (with "component": id), SVG (with "svg": source), STAR, POLYGON, and COPY (with "of": id, and "layers": {"layer name": props} to change in it). Children need no op or parent. See editing in get_file for more, such as variables, styles, pages, variants and what each editor has
{"op":"set","node":id,...props}
{"op":"move","node":id,"parent":id if another,"index":0}
{"op":"delete","nodes":[id]}
{"op":"effect"} and {"op":"image"}: Ligma's own effects and AI image tools, listed by get_design_system
"$card" stands for a layer an earlier change in the call made with "as":"card".
Props are as get_nodes shows them: name, x, y, width, height, rotation, opacity, hidden, absolute, sizing ["fill","hug"], layout {direction, gap, padding, align, wrap} or null, fills ["#RRGGBB", {"variable": name}, {"gradient":"linear","angle":180,"stops":["#RRGGBB 0%", ...]}, {"image": link or path}], fillStyle name, stroke {paint, weight, align}, radius, effects [{"kind":"drop_shadow", x, y, blur, spread, color}], clip, text "..." or {text, font "Inter Bold", size, lineHeight, letterSpacing, color, align, style}, properties {name: value} of an INSTANCE.
Prefer auto layout to x and y."##;

/// What `tools/list` answers
pub fn list() -> Vec<Value> {
    let file = json!({ "type": "string", "description": "Key from list_files, or the file's Figma link" });
    let read = json!({ "type": "string", "description": "Key, link, or \"current\" for the user's" });
    let task = json!({ "type": "string", "description": "From propose_task" });
    // Explained in the answers that have more to read, to stay small
    let from = json!({ "type": "integer" });
    let tool = |name: &str, title: &str, description: &str, properties: Value, required: Value| {
        // Not destructive: a task is the user's to allow and undo, and what
        // it deletes stays until they keep the changes
        let reads = !matches!(name, "propose_task" | "check_task" | "edit" | "finish_task" | "suggest_guide" | "open_file" | "export_nodes");
        let annotations =
            if reads { json!({ "readOnlyHint": true, "openWorldHint": false }) } else { json!({ "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false }) };
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
            "annotations": annotations,
        })
    };
    vec![
        tool(
            "list_files",
            "List files",
            "The files open in the user's Ligma tabs: key, name, editor, if on screen, and the current one. One asleep wakes \
             as you use it.",
            json!({}),
            json!([]),
        ),
        tool(
            "open_file",
            "Open a file",
            "Opens a file that isn't in a tab, or makes one in the user's drafts. Asks the user first.",
            json!({
                "file": { "type": "string", "description": "Its Figma link, key, or name if they used it lately" },
                "new": { "enum": ["design", "figjam", "slides", "buzz"], "description": "To make one instead, with name" },
                "name": { "type": "string" },
            }),
            json!([]),
        ),
        tool(
            "get_file",
            "Get file",
            "A file's pages, the one the user is on with its top layers or slides, and their selection.",
            json!({ "file": read, "from": from }),
            json!(["file"]),
        ),
        tool(
            "get_nodes",
            "Get layers",
            "Layers in detail as a tree: size, auto layout, fills, strokes, text, effects, components, and the variables and styles \
             they use. A layer with childCount in place of children has more to read: pass its id.",
            json!({
                "file": read,
                "nodes": {
                    "type": "array",
                    "items": { "type": "string" },
                    "maxItems": 20,
                    "description": "Ids of layers or pages, or \"page\" for the user's. Their selection if left out",
                },
                "depth": { "type": "integer", "minimum": 0, "maximum": 10, "description": "Levels of children. 3 if left out" },
                "from": from,
            }),
            json!(["file"]),
        ),
        tool(
            "find_nodes",
            "Find layers",
            "Finds layers by name or text, by type, or both.",
            json!({
                "file": read,
                "query": { "type": "string", "description": "Part of the layer's name or text, in any case" },
                "types": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Figma's layer types, such as FRAME, TEXT, INSTANCE, COMPONENT, STICKY or SLIDE",
                },
                "page": { "type": "string", "description": "A page's id, or \"all\". The user's if left out" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "50 if left out" },
            }),
            json!(["file"]),
        ),
        tool(
            "get_screenshot",
            "Get screenshot",
            "An image of a layer, to see how it looks. Measure and take colors with get_nodes.",
            json!({
                "file": read,
                "node": { "type": "string", "description": "A layer's id, or \"page\". Their selection if left out" },
                "scale": { "type": "number", "minimum": 0.1, "maximum": 4, "description": "1 if left out. Large layers are scaled down" },
            }),
            json!(["file"]),
        ),
        tool(
            "export_nodes",
            "Export layers",
            "Saves layers as files in a folder on the user's computer, such as icons and photos a page you build needs. Replaces files \
             there with the same names, and returns the paths.",
            json!({
                "file": read,
                "nodes": { "type": "array", "items": { "type": "string" }, "maxItems": 50, "description": "Ids, or \"selection\"" },
                "folder": { "type": "string", "description": "Absolute, or from the folder you work in. Made if it isn't there" },
                "format": { "enum": ["svg", "png", "jpg", "pdf", "original"], "description": "original saves the images in the layers, as they were uploaded" },
                "scale": { "type": "number", "minimum": 0.1, "maximum": 4, "description": "Of png and jpg. 1 if left out" },
            }),
            json!(["file", "nodes", "folder", "format"]),
        ),
        tool(
            "get_design_system",
            "Get design system",
            "The variables, styles and components defined in a file, or Ligma's own effects and image tools with kinds [\"effects\"].",
            json!({
                "file": read,
                "query": { "type": "string", "description": "Part of the name, in any case" },
                "kinds": { "type": "array", "items": { "enum": TYPES }, "description": "All but effects if left out" },
            }),
            json!(["file"]),
        ),
        tool(
            "propose_task",
            "Propose a task",
            "Asks the user to allow a set of changes, before any edit. Cover the whole job at once, in every file it needs, and no \
             more than it needs: anything beyond asks them again. If it returns waiting, call check_task until they answer.",
            json!({
                "goal": { "type": "string", "description": "What you'll do, in one short sentence the user reads" },
                "files": {
                    "type": "array",
                    "maxItems": 10,
                    "items": {
                        "type": "object",
                        "properties": {
                            "file": file,
                            "areas": {
                                "type": "array",
                                "items": { "type": "string" },
                                "maxItems": 20,
                                "description": "Ids of the layers to work in, with all they hold, or of a page. \"design_system\" for variables and styles, \"pages\" for whole pages",
                            },
                        },
                        "required": ["file", "areas"],
                    },
                },
                "kinds": { "type": "array", "items": { "enum": ["add", "change", "delete"] } },
            }),
            json!(["goal", "files", "kinds"]),
        ),
        tool(
            "check_task",
            "Check a task",
            "Whether the user allowed a task, or something more in it, and whether they kept or undid the changes. Waits a while for \
             their answer.",
            json!({ "task": task }),
            json!(["task"]),
        ),
        tool(
            "edit",
            "Edit a file",
            EDIT,
            json!({
                "task": task,
                "file": file,
                "changes": { "type": "array", "items": { "type": "object" }, "maxItems": 100 },
            }),
            json!(["task", "file", "changes"]),
        ),
        tool(
            "finish_task",
            "Finish a task",
            "Ends a task once its changes are made, for the user to keep or undo them.",
            json!({
                "task": task,
                "summary": { "type": "string", "description": "What you did, in a sentence or two the user reads" },
            }),
            json!(["task", "summary"]),
        ),
        tool(
            "suggest_guide",
            "Suggest a guide",
            "Suggests rules for a file's guide, which the user keeps for every later session in it. They choose which to save. For \
             what they asked you to always do there, or corrected you on, not for this job alone.",
            json!({
                "file": file,
                "add": {
                    "type": "array",
                    "items": { "type": "string" },
                    "maxItems": 10,
                    "description": "Rules, each one short sentence that makes sense on its own",
                },
                "remove": { "type": "array", "items": { "type": "string" }, "maxItems": 10, "description": "Rules of the guide, word for word" },
            }),
            json!(["file"]),
        ),
    ]
}

/// The file the user is in, for tools that only read. What changes a file
/// takes its key, as the user may have switched tabs by then
const CURRENT: &str = "current";

fn is_current(wanted: &str) -> bool {
    wanted.trim().eq_ignore_ascii_case(CURRENT)
}

pub fn exists(name: &str) -> bool {
    list().iter().any(|tool| tool["name"] == name)
}

/// Checks `args` against the tool's schema, the parts of it the tools above
/// use. The launcher may be another version than the running Ligma, and not
/// every client checks
fn check(name: &str, args: &Value) -> Result<Map<String, Value>, String> {
    let tool = list().into_iter().find(|tool| tool["name"] == name).ok_or_else(|| format!("There's no tool {name}"))?;
    let schema = &tool["inputSchema"];
    let args = args.as_object().ok_or("Arguments must be an object")?;
    for required in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if args.get(required).is_none_or(Value::is_null) {
            return Err(format!("{name} needs {required}: {}", schema["properties"][required]["description"].as_str().unwrap_or_default()));
        }
    }
    let mut checked = Map::new();
    // Some clients send null for what's left out
    for (key, value) in args.iter().filter(|(_, value)| !value.is_null()) {
        let Some(property) = schema["properties"].get(key) else {
            let known: Vec<&String> = schema["properties"].as_object().into_iter().flat_map(Map::keys).collect();
            return Err(format!("{name} has no argument {key}. It takes {known:?}"));
        };
        check_value(key, value, property)?;
        checked.insert(key.clone(), value.clone());
    }
    Ok(checked)
}

fn check_value(key: &str, value: &Value, schema: &Value) -> Result<(), String> {
    if let Some(allowed) = schema["enum"].as_array() {
        return if allowed.contains(value) { Ok(()) } else { Err(format!("{key} can be {}", schema["enum"])) };
    }
    let kind = schema["type"].as_str().unwrap_or_default();
    let fits = match kind {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    };
    if !fits {
        return Err(format!("{key} must be of type {kind}"));
    }
    if let Some(number) = value.as_f64() {
        let (least, most) = (schema["minimum"].as_f64(), schema["maximum"].as_f64());
        if least.is_some_and(|least| number < least) || most.is_some_and(|most| number > most) {
            return Err(format!("{key} must be from {} to {}", schema["minimum"], schema["maximum"]));
        }
    }
    if let Some(items) = value.as_array() {
        if schema["maxItems"].as_u64().is_some_and(|most| items.len() as u64 > most) {
            return Err(format!("{key} takes {} at most", schema["maxItems"]));
        }
        return items.iter().try_for_each(|item| check_value(key, item, &schema["items"]));
    }
    if let Some(fields) = value.as_object() {
        if let Some(missing) = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|name| fields.get(*name).is_none_or(Value::is_null)) {
            return Err(format!("Each of {key} needs {missing}"));
        }
        return fields.iter().try_for_each(|(name, value)| check_value(name, value, &schema["properties"][name]));
    }
    Ok(())
}

/// Runs a tool and returns its MCP content, or why it couldn't. The guides
/// of the files it used come along, unless the caller has them
pub fn call(app: &AppHandle, caller: &Caller, name: &str, args: &Value) -> Result<Value, String> {
    let args = check(name, args)?;
    let files = crate::tabs::file_tabs(app);
    let used = match args.get("files").and_then(Value::as_array) {
        Some(entries) => entries.iter().map(|entry| &entry["file"]).collect(),
        None => args.get("file").into_iter().collect::<Vec<_>>(),
    };
    let keys: Vec<String> = used.into_iter().filter_map(|file| Some(find_to_read(&files, file.as_str()?).ok()?.key.clone())).collect();
    if !matches!(name, "propose_task" | "check_task" | "finish_task" | "edit") {
        tasks::reading(app, caller, &keys);
    }
    let mut content = run(app, caller, name, args, &files)?;
    // Where work begins, agents get it again: one may have lost it since, or
    // share its connection with others
    guides::attach(caller, &keys, matches!(name, "get_file" | "propose_task"), &mut content);
    Ok(content)
}

fn run(app: &AppHandle, caller: &Caller, name: &str, mut args: Map<String, Value>, files: &[FileTab]) -> Result<Value, String> {
    let field = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default();
    let list = |name: &str| args.get(name).map(tasks::words).unwrap_or_default();
    let done = match name {
        "propose_task" => {
            let mut wanted = Vec::new();
            for entry in args["files"].as_array().into_iter().flatten() {
                let areas = tasks::area_ids(entry);
                if areas.is_empty() {
                    return Err("Each file needs areas, the ids of the layers or the page to work in.".into());
                }
                wanted.push((find(files, entry["file"].as_str().unwrap_or_default())?, areas));
            }
            Some(tasks::propose(app, caller, &Value::Object(args.clone()), &wanted)?)
        }
        "open_file" => {
            let open = args.get("new").is_none().then(|| find(files, field("file")).ok()).flatten();
            match open {
                Some(file) => Some(json!({ "status": "open", "key": file.key, "name": file.name })),
                None => Some(super::files::open(app, caller, field("file"), args.get("new").and_then(Value::as_str), field("name"))?),
            }
        }
        "check_task" => Some(tasks::check(field("task"))?),
        "edit" => Some(tasks::edit(app, caller, field("task"), find(files, field("file"))?, &args["changes"])?),
        "suggest_guide" => Some(guides::suggest(app, caller, find(files, field("file"))?, &list("add"), &list("remove"))?),
        "finish_task" => Some(tasks::finish(app, field("task"), field("summary"))?),
        _ => None,
    };
    if let Some(done) = done {
        return Ok(text(&done));
    }
    if name == "list_files" {
        let files: Vec<Value> = files.iter().map(listed).collect();
        let mut result = json!({ "files": files });
        if files.is_empty() {
            result["note"] = json!("No files are open. Open one, or make one, with open_file.");
        }
        return Ok(text(&result));
    }
    let wanted = args.shift_remove("file").and_then(|file| file.as_str().map(str::to_owned)).unwrap_or_default();
    let file = find_to_read(files, &wanted)?;
    args.insert("client".into(), json!(tasks::client_title(caller.client.as_deref())));
    let mut result = super::page::run(app, file, name, &Value::Object(args))?;
    // To go on with, as "current" may be another file by the next call
    if name == "get_file" || is_current(&wanted) {
        if let Some(result) = result.as_object_mut() {
            result.shift_insert(0, "file".into(), json!({ "key": file.key, "name": file.name }));
        }
    }
    // An image goes beside the text rather than in it
    let image = result.as_object_mut().and_then(|result| result.shift_remove("image"));
    // Files are the launcher's to save, which runs where the agent works and
    // with its permissions
    let saves = result.as_object_mut().and_then(|result| result.shift_remove("files"));
    let mut content = text(&result);
    if let (Some(files), Some(content)) = (saves, content.as_array_mut()) {
        content.push(json!({ "type": super::launcher::FILES, "files": files }));
    }
    if let (Some(image), Some(content)) = (image, content.as_array_mut()) {
        content.insert(0, json!({ "type": "image", "data": image, "mimeType": "image/png" }));
    }
    Ok(content)
}

fn text(value: &Value) -> Value {
    json!([{ "type": "text", "text": value.to_string() }])
}

/// Editors with a plugin API, which reading a file goes through
pub(super) fn readable(editor: &str) -> bool {
    matches!(editor, "design" | "board" | "slides" | "buzz")
}

fn listed(file: &FileTab) -> Value {
    let editor = if file.editor == "board" { "figjam" } else { file.editor };
    let mut out = json!({ "key": file.key, "name": file.name, "editor": editor });
    if file.shown {
        out["onScreen"] = json!(true);
    }
    if file.current {
        out["current"] = json!(true);
    }
    if file.resting {
        out["asleep"] = json!(true);
    }
    if !readable(file.editor) {
        out["unsupported"] = json!("Figma has no plugin API in this editor, so Ligma can't read it");
    }
    out
}

/// As `find`, or the file the user is in
fn find_to_read<'a>(files: &'a [FileTab], wanted: &str) -> Result<&'a FileTab, String> {
    if !is_current(wanted) {
        return find(files, wanted);
    }
    match files.iter().find(|file| file.current) {
        Some(file) => find(files, &file.key),
        None => Err("The user isn't in a file right now. Ask which one they mean, or see list_files for those open.".into()),
    }
}

/// The open file `wanted` means: its key, its link, or its name if no other
/// has it
fn find<'a>(files: &'a [FileTab], wanted: &str) -> Result<&'a FileTab, String> {
    let wanted = wanted.trim();
    if is_current(wanted) {
        return Err("Pass the file's key here, which get_file gives for \"current\", so this stays with that file if the user switches tabs.".into());
    }
    let linked = wanted.parse().ok().and_then(|url| crate::tabs::file_key(&url));
    let key = linked.as_deref().unwrap_or(wanted);
    let file = match files.iter().find(|file| file.key == key) {
        Some(file) => file,
        None => {
            let mut named = files.iter().filter(|file| file.name.to_lowercase() == wanted.to_lowercase());
            match (named.next(), named.next()) {
                (Some(file), None) => file,
                (Some(_), Some(_)) => return Err(format!("More than one open file is named {wanted}. Pass its key from list_files.")),
                _ => return Err("That file isn't open in Ligma. Use list_files, or open_file with its link or name.".into()),
            }
        }
    };
    if !readable(file.editor) {
        return Err("Figma has no plugin API in this file's editor, so Ligma can't read it.".into());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(key: &str, name: &str, editor: &'static str) -> FileTab {
        FileTab { tab: 1, key: key.into(), name: name.into(), editor, shown: false, current: false, resting: false }
    }

    #[test]
    fn finds_the_file_the_user_is_in() {
        let mut files = [file("abc", "Shop", "design"), file("def", "Plan", "board"), file("jkl", "Site", "site")];
        files[0].shown = true;
        let read = |files: &[FileTab], wanted: &str| find_to_read(files, wanted).map(|file| file.key.clone());
        assert!(read(&files, "current").unwrap_err().contains("isn't in a file"));
        files[1].current = true;
        assert_eq!(read(&files, " Current "), Ok("def".into()));
        assert_eq!(read(&files, "shop"), Ok("abc".into()));
        assert!(find(&files, "current").is_err_and(|why| why.contains("key")));
        assert_eq!(listed(&files[1])["current"], true);
        files[1].current = false;
        files[2].current = true;
        assert!(read(&files, "current").unwrap_err().contains("plugin API"));
    }

    #[test]
    fn finds_a_file_by_key_link_or_name() {
        let files = [file("abc", "Shop", "design"), file("def", "Same", "board"), file("ghi", "Same", "design"), file("jkl", "Site", "site")];
        let key = |wanted: &str| find(&files, wanted).map(|file| file.key.as_str());
        assert_eq!(key("abc"), Ok("abc"));
        assert_eq!(key("https://www.figma.com/design/abc/Shop?node-id=1-2"), Ok("abc"));
        assert_eq!(key("shop"), Ok("abc"));
        assert!(key("Same").unwrap_err().contains("More than one"));
        assert!(key("nope").unwrap_err().contains("isn't open"));
        assert!(key("jkl").unwrap_err().contains("plugin API"));
    }

    #[test]
    fn checks_arguments() {
        assert!(check("get_nodes", &json!({ "file": "a", "nodes": ["1:2"], "depth": 2 })).is_ok());
        assert!(!check("get_nodes", &json!({ "file": "a", "depth": null })).unwrap().contains_key("depth"));
        for (args, why) in [
            (json!({}), "needs file"),
            (json!({ "file": null }), "needs file"),
            (json!({ "file": "a", "depth": 11 }), "from 0 to 10"),
            (json!({ "file": "a", "nodes": "1:2" }), "type array"),
            (json!({ "file": "a", "nodes": [1] }), "type string"),
            (json!({ "file": "a", "node": "1:2" }), "no argument node"),
        ] {
            assert!(check("get_nodes", &args).unwrap_err().contains(why), "{args}");
        }
        let files = |file: Value| json!({ "goal": "a", "kinds": ["add"], "files": [file] });
        assert!(check("propose_task", &files(json!({ "file": "a", "areas": ["1:2"] }))).is_ok());
        assert!(check("propose_task", &files(json!({ "file": "a" }))).unwrap_err().contains("needs areas"));
        assert!(check("propose_task", &files(json!({ "file": "a", "areas": null }))).unwrap_err().contains("needs areas"));
        assert!(check("propose_task", &files(json!({ "file": "a", "areas": [1] }))).unwrap_err().contains("type string"));
        assert!(check("propose_task", &files(json!("a"))).unwrap_err().contains("type object"));
        assert!(check("get_design_system", &json!({ "file": "a", "kinds": ["colors"] })).unwrap_err().contains("can be"));
    }

    #[test]
    fn stays_small() {
        // Some 2,500 tokens in every session. What only some files need goes in
        // get_file's answer instead (`EDITS` in page.js)
        let size = serde_json::to_string(&list()).unwrap().len();
        assert!(size < 9900, "{size}");
    }
}
