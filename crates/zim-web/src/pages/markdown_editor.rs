//! The `.md` editor: Milkdown (Crepe) WYSIWYG behind the same props as the
//! textarea (`EditorProps`: the file + `on_change`). The bundle is a
//! lazily-imported static asset, fetched on the first `.md` open so the
//! SPA's initial load doesn't carry it. Like the textarea it is uncontrolled:
//! mounted once per `(path, rev)` with the loaded text, then left to the
//! user; the parent owns saving.
//!
//! YAML frontmatter is split off before Milkdown sees it (it would read the
//! fences as a rule and a heading) and edited as plain text in a textarea
//! above the body; every edit emits the rejoined full note.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

use crate::markdown::{
    is_edit, join_frontmatter, split_frontmatter, typed_frontmatter, Frontmatter,
};

use crate::pages::vault_editor::EditorProps;

#[wasm_bindgen(inline_js = r#"
let loaded;
function ensureCss() {
  if (document.getElementById("milkdown-css")) return;
  const link = document.createElement("link");
  link.id = "milkdown-css";
  link.rel = "stylesheet";
  link.href = "/static/milkdown/milkdown.css";
  document.head.appendChild(link);
}
// Fetch the Crepe bundle + its stylesheet on first use only.
export async function mount(el, markdown, onChange) {
  ensureCss();
  loaded ??= import("/static/milkdown/milkdown.js");
  return (await loaded).mount(el, markdown, onChange);
}
"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn mount(
        el: &web_sys::Element,
        markdown: &str,
        on_change: &Closure<dyn FnMut(String)>,
    ) -> Result<JsValue, JsValue>;
}

/// A mounted Crepe instance.
#[wasm_bindgen]
extern "C" {
    type Handle;
    #[wasm_bindgen(method, js_name = getMarkdown)]
    fn get_markdown(this: &Handle) -> String;
    #[wasm_bindgen(method)]
    fn destroy(this: &Handle) -> js_sys::Promise;
}

/// What a mount/unmount race needs to remember.
#[derive(Default)]
struct Session {
    handle: Option<Handle>,
    baseline: Option<String>,
    /// The effect's cleanup ran (the note changed or the pane closed).
    closed: bool,
}

/// The note as last edited, in the parts the two editors own.
struct Note {
    /// `(open, yaml, close)` of the frontmatter, if the note has one.
    frontmatter: Option<(String, String, String)>,
    body: String,
}

impl Note {
    fn new(text: &str) -> Self {
        let (fm, body) = split_frontmatter(text);
        Self {
            frontmatter: fm.map(|f| (f.open.into(), f.yaml.into(), f.close.into())),
            body: body.into(),
        }
    }

    fn text(&self) -> String {
        let fm = self
            .frontmatter
            .as_ref()
            .map(|(open, yaml, close)| Frontmatter { open, yaml, close });
        join_frontmatter(fm, &self.body)
    }
}

/// Grow the frontmatter textarea to its content (left to its `rows` while
/// it isn't laid out yet).
fn fit(el: &web_sys::HtmlTextAreaElement) {
    let style = el.style();
    let _ = style.set_property("height", "auto");
    let h = el.scroll_height();
    if h > 0 {
        let _ = style.set_property("height", &format!("{h}px"));
    }
}

#[function_component(MarkdownEditor)]
pub fn markdown_editor(props: &EditorProps) -> Html {
    let file = &props.file;
    let root = use_node_ref();
    let yaml_ref = use_node_ref();
    let text = file.text.clone().unwrap_or_default();
    let note = use_mut_ref(|| Note::new(&text));
    let yaml_rows = split_frontmatter(&text)
        .0
        .map(|f| f.yaml.lines().count().max(1).to_string());
    {
        let root = root.clone();
        let yaml_ref = yaml_ref.clone();
        let note = note.clone();
        let on_change = props.on_change.clone();
        use_effect_with((file.path.clone(), file.rev), move |_| {
            *note.borrow_mut() = Note::new(&text);
            // Uncontrolled like the plain textarea: written once per load.
            if let Some(el) = yaml_ref.cast::<web_sys::HtmlTextAreaElement>() {
                if let Some((_, yaml, _)) = &note.borrow().frontmatter {
                    el.set_value(yaml);
                }
                fit(&el);
            }
            let body = note.borrow().body.clone();
            let session = Rc::new(RefCell::new(Session::default()));
            let cb = {
                let session = session.clone();
                Closure::<dyn FnMut(String)>::new(move |md: String| {
                    if is_edit(session.borrow().baseline.as_deref(), &md) {
                        let text = {
                            let mut n = note.borrow_mut();
                            n.body = md;
                            n.text()
                        };
                        on_change.emit(text);
                    }
                })
            };
            if let Some(el) = root.cast::<web_sys::Element>() {
                let session = session.clone();
                spawn_local(async move {
                    let res = mount(&el, &body, &cb).await;
                    match res {
                        Ok(h) => {
                            let h: Handle = h.unchecked_into();
                            if session.borrow().closed {
                                let _ = h.destroy();
                                return;
                            }
                            let mut s = session.borrow_mut();
                            s.baseline = Some(h.get_markdown());
                            s.handle = Some(h);
                            // `cb` must outlive the editor: leak it to the
                            // page's lifetime (one small closure per open).
                            cb.forget();
                        }
                        Err(e) => web_sys::console::error_1(&e),
                    }
                });
            }
            move || {
                let mut s = session.borrow_mut();
                s.closed = true;
                if let Some(h) = s.handle.take() {
                    let _ = h.destroy();
                }
            }
        });
    }

    // Frontmatter edits are always edits: the YAML isn't re-serialized.
    let oninput = {
        let note = note.clone();
        let on_change = props.on_change.clone();
        Callback::from(move |e: InputEvent| {
            let el: web_sys::HtmlTextAreaElement = e.target_unchecked_into();
            fit(&el);
            let text = {
                let mut n = note.borrow_mut();
                let Some((open, yaml, _)) = n.frontmatter.as_mut() else {
                    return;
                };
                *yaml = typed_frontmatter(open, &el.value());
                n.text()
            };
            on_change.emit(text);
        })
    };

    let key = format!("{}#{}", file.path, file.rev);
    html! {
        <>
            if let Some(rows) = yaml_rows {
                <textarea class="md-frontmatter" key={format!("fm:{key}")} ref={yaml_ref}
                    {oninput} {rows} spellcheck="false" autocomplete="off"
                    aria-label="Frontmatter" />
            }
            <div class="milkdown-wrap" {key} ref={root} />
        </>
    }
}
