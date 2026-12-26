//! The tools AI tools get, and which file a call is for. Few and general,
//! as many clients put every tool's description in front of the AI model
//! in every session

use serde_json::{json, Map, Value};
use tauri::AppHandle;

use crate::tabs::FileTab;

const TYPES: [&str; 3] = ["variables", "styles", "components"];

/// What `tools/list` answers
pub fn list() -> Vec<Value> {
    let file = json!({ "type": "string", "description": "Key from list_files, or the file's Figma link" });
    let tool = |name: &str, title: &str, description: &str, properties: Value, required: Value| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        })
    };
    vec![
        tool(
            "list_files",
            "List files",
            "The Figma files open in the user's Ligma tabs: key, name, editor, and which are on screen. A sleeping file wakes on its \
             own when you use it, which can take a while.",
            json!({}),
            json!([]),
        ),
        tool(
            "get_file",
            "Get file",
            "A file's pages, what the user has selected, and the top layers of the page they're on, or its slides.",
            json!({ "file": file }),
            json!(["file"]),
        ),
        tool(
            "get_nodes",
            "Get layers",
            "Layers in detail as a tree: size, auto layout, fills, strokes, text, effects, components, and the variables and styles \
             they use. A layer with childCount in place of children has more to read: pass its id.",
            json!({
                "file": file,
                "nodes": {
                    "type": "array",
                    "items": { "type": "string" },
                    "maxItems": 20,
                    "description": "Ids of layers or pages. Leave out for the user's selection",
                },
                "depth": { "type": "integer", "minimum": 0, "maximum": 10, "description": "Levels of children. 3 if left out" },
            }),
            json!(["file"]),
        ),
        tool(
            "find_nodes",
            "Find layers",
            "Finds layers by name or text, by type, or both.",
            json!({
                "file": file,
                "query": { "type": "string", "description": "Part of the layer's name or text, in any case" },
                "types": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Figma's layer types, such as FRAME, TEXT, INSTANCE, COMPONENT, STICKY or SLIDE",
                },
                "page": { "type": "string", "description": "A page's id, or \"all\". The page the user is on if left out" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "50 if left out" },
            }),
            json!(["file"]),
        ),
        tool(
            "get_screenshot",
            "Get screenshot",
            "An image of a layer, to see how it looks. Take measurements and colors from get_nodes instead.",
            json!({
                "file": file,
                "node": { "type": "string", "description": "A layer's id. The user's selection if left out" },
                "scale": { "type": "number", "minimum": 0.1, "maximum": 4, "description": "1 if left out. Large layers are scaled down" },
            }),
            json!(["file"]),
        ),
        tool(
            "get_design_system",
            "Get design system",
            "The variables, styles and components defined in a file.",
            json!({
                "file": file,
                "query": { "type": "string", "description": "Part of the name, in any case" },
                "kinds": { "type": "array", "items": { "enum": TYPES }, "description": "All of them if left out" },
            }),
            json!(["file"]),
        ),
    ]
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
        if !args.contains_key(required) {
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
    Ok(())
}

/// Runs a tool and returns its MCP content, or why it couldn't
pub fn call(app: &AppHandle, name: &str, args: &Value) -> Result<Value, String> {
    let mut args = check(name, args)?;
    let files = crate::tabs::file_tabs(app);
    if name == "list_files" {
        let files: Vec<Value> = files.iter().map(listed).collect();
        let mut result = json!({ "files": files });
        if files.is_empty() {
            result["note"] = json!("No files are open. Ask the user to open one in Ligma.");
        }
        return Ok(text(&result));
    }
    let wanted = args.shift_remove("file").and_then(|file| file.as_str().map(str::to_owned)).unwrap_or_default();
    let file = find(&files, &wanted)?;
    let mut result = super::page::run(app, file, name, &Value::Object(args))?;
    // An image goes beside the text rather than in it
    let image = result.as_object_mut().and_then(|result| result.shift_remove("image"));
    let mut content = text(&result);
    if let (Some(image), Some(content)) = (image, content.as_array_mut()) {
        content.insert(0, json!({ "type": "image", "data": image, "mimeType": "image/png" }));
    }
    Ok(content)
}

fn text(value: &Value) -> Value {
    json!([{ "type": "text", "text": value.to_string() }])
}

/// Editors with a plugin API, which reading a file goes through
fn readable(editor: &str) -> bool {
    matches!(editor, "design" | "board" | "slides" | "buzz")
}

fn listed(file: &FileTab) -> Value {
    let editor = if file.editor == "board" { "figjam" } else { file.editor };
    let mut out = json!({ "key": file.key, "name": file.name, "editor": editor });
    if file.shown {
        out["onScreen"] = json!(true);
    }
    if file.resting {
        out["asleep"] = json!(true);
    }
    if !readable(file.editor) {
        out["unsupported"] = json!("Figma has no plugin API in this editor, so Ligma can't read it");
    }
    out
}

/// The open file `wanted` means: its key, its link, or its name if no other
/// has it
fn find<'a>(files: &'a [FileTab], wanted: &str) -> Result<&'a FileTab, String> {
    let wanted = wanted.trim();
    let linked = wanted.parse().ok().and_then(|url| crate::tabs::file_key(&url));
    let key = linked.as_deref().unwrap_or(wanted);
    let file = match files.iter().find(|file| file.key == key) {
        Some(file) => file,
        None => {
            let mut named = files.iter().filter(|file| file.name.to_lowercase() == wanted.to_lowercase());
            match (named.next(), named.next()) {
                (Some(file), None) => file,
                (Some(_), Some(_)) => return Err(format!("More than one open file is named {wanted}. Pass its key from list_files.")),
                _ => return Err("That file isn't open in Ligma. Use list_files, or ask the user to open it in a tab.".into()),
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
        FileTab { tab: 1, key: key.into(), name: name.into(), editor, shown: false, resting: false }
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
            (json!({ "file": "a", "depth": 11 }), "from 0 to 10"),
            (json!({ "file": "a", "nodes": "1:2" }), "type array"),
            (json!({ "file": "a", "nodes": [1] }), "type string"),
            (json!({ "file": "a", "node": "1:2" }), "no argument node"),
        ] {
            assert!(check("get_nodes", &args).unwrap_err().contains(why), "{args}");
        }
        assert!(check("get_design_system", &json!({ "file": "a", "kinds": ["colors"] })).unwrap_err().contains("can be"));
    }

    #[test]
    fn stays_small() {
        // Under 1,000 tokens, against some 65,000 for Figwright's 135 tools
        assert!(serde_json::to_string(&list()).unwrap().len() < 4000);
    }
}
