//! Native SDK fixture for the independent terminal UI bridge.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    OnceLock,
};

use rpi_plugin_sdk::{PluginApi, RuntimeActionId, StbStringRef};
use serde_json::{json, Value};

// UiNotify was added to the host after the workspace SDK pin.
const UI_NOTIFY: u32 = 34;

static HOST: OnceLock<PluginApi> = OnceLock::new();

fn action(id: u32, args: Value) -> bool {
    let Some(api) = HOST.get() else {
        return false;
    };
    let (code, _) = rpi_plugin_sdk::call_action!(*api, id, &args.to_string());
    code == 0
}

static START: AtomicUsize = AtomicUsize::new(0);
static END: AtomicUsize = AtomicUsize::new(0);
static KEYS: AtomicUsize = AtomicUsize::new(0);
rpi_plugin_sdk::event_handler! {
    fn observe(event,_owner) {
        use rpi_plugin_sdk::EventTag;
        match event.tag() {
            EventTag::UiPromptStart=>{START.fetch_add(1,Ordering::Relaxed);}
            EventTag::UiPromptEnd=>{END.fetch_add(1,Ordering::Relaxed);}
            EventTag::Input=>{
                let data:Value=serde_json::from_str(&event.data_text().unwrap_or_default()).unwrap_or_default();
                if data["key"]=="f7" && data["kind"]=="press" { KEYS.fetch_add(1,Ordering::Relaxed);return 3; }
            }
            _=>{}
        }
        0
    }
}
rpi_plugin_sdk::string_handler! {
    fn complete(input,out,_owner) {
        let query:Value=serde_json::from_str(input).unwrap_or_default();
        if query["argumentPrefix"] != "count" && !query["linePrefix"].as_str().is_some_and(|s|s.ends_with("#fixture")) {return 1;}
        let value=if query["argumentPrefix"].is_string(){"counts"}else{"#fixture-document"};
        out.write(json!({"items":[{"text":value,"label":"Native fixture candidate"}]}).to_string());0
    }
}
rpi_plugin_sdk::string_handler! {
    fn render_entry(input,out,_owner) {
        let query:Value=serde_json::from_str(input).unwrap_or_default();
        if query["customType"]!="rpc.fixture.display" {return 1;}
        out.write(json!({"text":"Rendered native entry fixture"}).to_string());0
    }
}
rpi_plugin_sdk::string_handler! {
    fn transform_markdown(input, out, _owner) {
        let query: Value = serde_json::from_str(input).unwrap_or_default();
        let Some(raw) = query["markdown"].as_str() else { return 1; };
        let replacement = raw.replace("Native branch response tree fixture transform", "Display-only fixture transformation");
        out.write(json!({"markdown":replacement}).to_string());
        0
    }
}
rpi_plugin_sdk::string_handler! {
    fn ui_fixture(args_json, out, _user_data) {
        let envelope: Value = serde_json::from_str(args_json).unwrap_or_default();
        let args = envelope["args"].as_str().unwrap_or_default();
        let value: Value = serde_json::from_str(args).unwrap_or_default();
        let response = match (args, value["action"].as_str()) {
            ("counts", _) => json!({"kind":"message","text":format!("Fixture input claimed {} selector opened {} closed {}", KEYS.load(Ordering::Relaxed),START.load(Ordering::Relaxed),END.load(Ordering::Relaxed))}),
            ("history",_)=>{
                if !action(RuntimeActionId::AppendEntry as u32,json!({"customType":"rpc.fixture.display","data":{"summary":"Original native entry fixture"}})){return 1;}
                json!({"kind":"message","text":"Entry saved"})
            }
            ("pet"|"pet-work",_)=>{
                let work = args == "pet-work";
                let state=json!({"version":1,"name":"Pet-Acceptance","animal":"cat","mood":"happy","layout":if work {"work"}else{""},"caption":if work{"Native work"}else{"Native stage"},"speaker":"pet","hint":"Example","auto":false});
                if !action(RuntimeActionId::SetStatus as u32,json!({"key":"rpi.pet","value":state.to_string()})){return 1;}
                json!({"kind":"message","text":"Activated stage"})
            }
            ("pet-off",_)=>{
                if !action(RuntimeActionId::SetStatus as u32,json!({"key":"rpi.pet","value":""})){return 1;}
                json!({"kind":"message","text":"Restored transcript"})
            }
            ("panels", _) => {
                if !action(22,json!({"id":"fixture-panel","op":"register","type":"text","slot":"editor.above","border":false})) || !action(22,json!({"id":"fixture-panel","op":"update","text":"Native passive panel contents"})) {return 1;}
                json!({"kind":"message","text":"Registered panel"})
            }
            ("rails", _) => {
                if !action(22,json!({"id":"fixture-panel","op":"configure","slot":"editor.below","anchor":"top-center"}))
                    || !action(22,json!({"id":"monitor","op":"register","slot":"sidebar.right","anchor":"right-center","width":25,"border":true}))
                    || !action(22,json!({"id":"monitor","op":"update","title":"Right monitor","text":"Total 余额 90%","highlights":[{"text":"90%","color":"warning"}]})){return 1;}
                json!({"kind":"message","text":"Added monitor"})
            }
            ("move", _) => {
                if !action(22,json!({"id":"monitor","op":"configure","slot":"sidebar.left","anchor":"bottom-left","offsetY":-1}))
                    || !action(22,json!({"id":"monitor","op":"update","title":"Left monitor"})){return 1;}
                json!({"kind":"message","text":"Moved monitor"})
            }
            ("clear", _) => {
                if !action(22,json!({"id":"monitor","op":"hide"})) || !action(22,json!({"id":"fixture-panel","op":"hide"})){return 1;}
                json!({"kind":"message","text":"Removed panels"})
            }
            ("side", _) => {
                if !action(25,json!({"op":"show"})) {return 1;}
                json!({"kind":"message","text":"Opened side thread"})
            }
            ("editor", _) => json!({"kind":"editor","title":"Fixture editor","initialText":"prefilled editor fixture"}),
            ("input", _) => json!({"kind":"input","title":"Fixture input","placeholder":"Value for the fixture"}),
            ("select",_) => json!({"kind":"selector","title":"Select a fixture","items":["Plain row",{"value":"item-2","label":"Structured row","description":"With a description"}]}),
            ("empty",_) => json!({"kind":"selector","items":[]}),
            ("markdown",_)=>json!({"kind":"message","markdown":true,"text":"### Fixture heading\n\n**Important** text with `code`."}),
            (_,Some("select"))=>json!({"kind":"message","text":format!("Fixture selected {}",value["value"].as_str().unwrap_or_default())}),
            (_,Some("cancel"))=>json!({"kind":"message","text":"Fixture cancelled"}),
            (_, Some("edit" | "input")) => json!({"kind":"message","text":format!("Fixture accepted {}", value["text"].as_str().unwrap_or_default())}),
            ("status-clear", _) => {
                if !action(RuntimeActionId::SetStatus as u32, json!({"key":"fixture-ui","value":""})) { return 1; }
                json!({"kind":"message","text":"Fixture footer cleared"})
            }
            _ => {
                if !action(RuntimeActionId::SetStatus as u32, json!({"key":"fixture-ui","value":"Fixture footer active"}))
                    || !action(UI_NOTIFY, json!({"message":"Fixture native notification"}))
                    || !action(RuntimeActionId::SetEditorText as u32, json!({"text":"tree fixture editor"}))
                    || !action(RuntimeActionId::SetEditorText as u32, json!({"text":"bridge","mode":"append","autoSendMs":1000}))
                {
                    return 1;
                }
                json!({"kind":"message","text":"Fixture applied editor actions"})
            }
        };
        if !out.is_available() { return 1; }
        out.write(response.to_string());
        0
    }
}

fn register(api: &PluginApi) -> i32 {
    let _ = HOST.set(*api);
    let Some(register) = api.register_command else {
        return 1;
    };
    if register(
        StbStringRef::from_str("rpc_ui_fixture"),
        StbStringRef::from_str("Exercise native terminal UI actions"),
        ui_fixture,
    ) != 0
    {
        return 1;
    }
    let Some(shortcut) = api.register_shortcut else {
        return 1;
    };
    let Some(event) = api.register_event_handler else {
        return 1;
    };
    let Some(markdown) = api.register_markdown_transformer else {
        return 1;
    };
    if markdown(
        StbStringRef::from_str("fixture"),
        transform_markdown,
        rpi_plugin_sdk::callbacks::free_string,
        api.user_data,
    ) != 0
    {
        return 1;
    }
    let Some(renderer) = api.register_entry_renderer else {
        return 1;
    };
    if shortcut(
        StbStringRef::from_str("f7"),
        StbStringRef::from_str("Fixture shortcut"),
    ) != 0
    {
        return 1;
    }
    for tag in [
        rpi_plugin_sdk::EventTag::UiPromptStart,
        rpi_plugin_sdk::EventTag::UiPromptEnd,
        rpi_plugin_sdk::EventTag::Input,
    ] {
        if event(tag, observe, api.user_data) != 0 {
            return 1;
        }
    }
    if renderer(
        StbStringRef::from_str("rpc.fixture.display"),
        render_entry,
        rpi_plugin_sdk::callbacks::free_string,
        api.user_data,
    ) != 0
    {
        return 1;
    }
    if rpi_plugin_sdk::register_autocomplete_provider(api, complete, api.user_data) != 0 {
        return 1;
    }
    rpi_plugin_sdk::register_command_completions(api, "rpc_ui_fixture", complete, api.user_data)
}

rpi_plugin_sdk::export_plugin!(register);
