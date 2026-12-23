// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::canvas;
use dokime_presentation::{
    artifacts,
    cycle::Section,
    document::Node,
    format,
    plots::{WINDOWS, window_label},
    quantity::Quantity,
    records,
    report::{self, Report, Subject},
};
use dokime_protocol::host::{DocumentCardKind, document_binding_result::Kind as Binding, document_card_body::Kind as Body};
use dokime_protocol::model::EvidenceScope;
use leptos::{html, prelude::*};
use send_wrapper::SendWrapper;
use std::time::Duration;
use wasm_bindgen::{JsCast, prelude::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{IntersectionObserver, IntersectionObserverEntry};

type Saved = &'static Report<'static>;
type Page = Subject<'static>;

pub fn printing() -> RwSignal<bool> {
    expect_context()
}

/// Notified each time the page finishes loading fonts.
#[derive(Clone, Copy)]
pub struct Fonts(pub Trigger);

pub fn app(r: Saved) -> impl IntoView {
    let printing = RwSignal::new(false);
    provide_context(printing);
    let before = window_event_listener(leptos::ev::beforeprint, move |_| printing.set(true));
    let after = window_event_listener(leptos::ev::afterprint, move |_| printing.set(false));
    on_cleanup(move || {
        before.remove();
        after.remove()
    });
    // An organization's own faces load only once text asks for them, after the first canvas was painted.
    let fonts = Fonts(Trigger::new());
    provide_context(fonts);
    let loaded = Closure::<dyn Fn()>::new(move || fonts.0.notify());
    document().fonts().add_event_listener_with_callback("loadingdone", loaded.as_ref().unchecked_ref()).unwrap();
    loaded.forget();
    let selected = RwSignal::new(r.selected);
    let dark = window().match_media("(prefers-color-scheme: dark)").unwrap().unwrap().matches();
    document().document_element().unwrap().set_class_name(if dark { "dark" } else { "light" });
    document().set_title(&format!("{} Report", r.brand));
    let collapsed = RwSignal::new(false);
    let select = move |i| {
        selected.set(i);
        window().scroll_to_with_x_and_y(0., 0.);
    };
    let navigation = (r.selected == 0).then(|| {
        let row = move |i: usize| {
            let s = r.subjects[i];
            view! {
                <button class:active=move||selected.get()==i on:click=move|_|select(i)>
                    {s.heading(i)}<small>{s.status}</small>
                </button>
            }
            .into_any()
        };
        view! {
            <nav hidden=move||collapsed.get()>
                {row(0)}
                {paged(r.subjects.len()-1,0,move|i|row(i+1))}
            </nav>
        }
    });
    view! {
        <style>{r.appearance.and_then(|a|a.stylesheet.as_deref()).unwrap_or_default()}</style>
        <header>
            {(r.selected==0).then(||view!{
                <button class="icon" title="Toggle Sidebar" aria-label="Toggle Sidebar" on:click=move|_|collapsed.update(|v|*v = !*v)>
                    <svg viewBox="0 0 24 24"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/></svg>
                </button>
            })}
            {r.logo(dark).map(|src|view!{<img src=src alt=""/>})}<strong>{r.brand}" Report"</strong><span>{report::date(r.metadata.generated_at)}</span></header>
        <div class="shell">{navigation}<main>
        {r.metadata.warnings.iter().map(|w|view!{<aside>{w.as_str()}</aside>}).collect_view()}
        {move||page(r,selected.get())}
        </main></div>
    }
}

pub fn observe(element: &web_sys::Element, visible: RwSignal<bool>) {
    let callback = Closure::<dyn Fn(js_sys::Array)>::new(move |entries: js_sys::Array| {
        for entry in entries.iter() {
            visible.try_set(entry.unchecked_into::<IntersectionObserverEntry>().is_intersecting());
        }
    });
    let observer = IntersectionObserver::new(callback.as_ref().unchecked_ref()).unwrap();
    observer.observe(element);
    let handle = SendWrapper::new((observer, callback));
    on_cleanup(move || handle.0.disconnect());
}

fn lazy(build: impl FnOnce() -> AnyView + Send + Sync + 'static) -> AnyView {
    let node = NodeRef::<html::Div>::new();
    let visible = RwSignal::new(false);
    node.on_load(move |el| observe(&el, visible));
    let printing = printing();
    let loaded = Memo::new(move |old: Option<&bool>| old == Some(&true) || visible.get() || printing.get());
    let build = StoredValue::new(Some(build));
    view! {<div class="lazy" node_ref=node>{move||loaded.get().then(||build.try_update_value(Option::take).flatten().unwrap()())}</div>}
        .into_any()
}

fn section(title: &'static str, subtitle: &'static str, body: impl FnOnce() -> AnyView + Send + Sync + 'static) -> (&'static str, AnyView) {
    section_with(title, subtitle, (), body)
}

/// A section with its own actions on the heading row.
fn section_with(
    title: &'static str, subtitle: &'static str, actions: impl IntoView + 'static, body: impl FnOnce() -> AnyView + Send + Sync + 'static,
) -> (&'static str, AnyView) {
    (
        title,
        view! {<section id=title.replace(' ', "-") data-execution-section=title>
            <div class="section-heading"><div><h2>{title}</h2><p>{subtitle}</p></div>{actions}</div>{lazy(body)}
        </section>}
        .into_any(),
    )
}

/// The document's Time Window, one choice for every plot with a time axis.
fn time_window(window: RwSignal<Option<f64>>) -> impl IntoView {
    let choices = WINDOWS
        .into_iter()
        .map(|w| {
            let on = move || window.get() == w;
            view! {<button class:active=on aria-pressed=move||on().to_string() on:click=move|_|window.set(w)>{window_label(w)}</button>}
        })
        .collect_view();
    view! {
        <div class="windows" role="group" aria-label="Time Window">{choices}</div>
        <p class="printed">{move||window.get().map(|w|format!("Time Window: Last {}", window_label(Some(w))))}</p>
    }
}

fn page(r: Saved, index: usize) -> AnyView {
    let s = r.subjects[index];
    let mut content = vec![];
    if s.case.is_some() {
        content.push(section("Parameters", "Values used for this case.", move || {
            pairs(r.parameters(s).into_iter().map(|p| (p.label, p.value)).collect())
        }));
    }
    let executions = s.executions(r);
    if s.case.is_none() || s.execution.is_some() {
        let sections = s.sections(r);
        if sections.contains(&Section::StepsAndCriteria) {
            content.push(section("Steps & Criteria", "Step durations and evaluation results in execution order.", move || {
                let (columns, rows) = s.steps(r);
                table(&columns, rows)
            }));
        }
        if executions.iter().any(|e| e.prompts.iter().any(|p| !p.prompts.is_empty())) {
            content.push(section("Prompts", "Operator requests and recorded answers.", move || {
                table(
                    &["Asked", "Prompt", "Message", "Answer", "Responder"],
                    executions.iter().flat_map(|e| &e.prompts).flat_map(|p| &p.prompts).filter_map(report::prompt).collect(),
                )
            }));
        }
        if sections.contains(&Section::Notes) {
            content.push(section("Operator Notes", "Observations recorded during the run.", move || {
                s.notes(r)
                    .map(|note| view! {<div><small>{report::note_heading(note)}</small><p>{note.message.as_str()}</p></div>})
                    .collect_view()
                    .into_any()
            }));
        }
        if sections.contains(&Section::Files) || sections.contains(&Section::Media) {
            content.push(section("Artifacts", "Files and media saved with this report.", move || files(r, s, None, false)));
        }
        if sections.contains(&Section::Report) {
            let window = RwSignal::new(None);
            let subtitle = "Measurements and plots at the time of capture.";
            content.push(section_with("Report", subtitle, time_window(window), move || match s.document() {
                Ok(Some(doc)) => view! {
                    {doc.warnings.iter().map(|w|view!{<aside>{w.message.as_str()}</aside>}).collect_view()}
                    {nodes(r,s,window,doc.nodes,&[])}
                }
                .into_any(),
                Err(e) => view! {<aside>{e}</aside>}.into_any(),
                _ => empty(),
            }));
        }
        if sections.contains(&Section::Records) {
            content.push(section("Records", "Search the event log and expand a record for details.", move || log(r, s, None)))
        }
        if sections.contains(&Section::Traceability) {
            content.push(section("Traceability", "Execution Context", move || trace(r, s, None)));
        }
    }
    let contents = s.execution.map(|_| {
        let links = content.iter().map(|&(title, _)| view! {<a href=format!("#{}", title.replace(' ', "-"))>{title}</a>}).collect_view();
        view! {<div class="tabs" role="navigation" aria-label="Contents">{links}</div>}
    });
    let content = content.into_iter().map(|(_, body)| body).collect_view();
    view! {<div class="heading"><h1>{s.heading(index)}</h1><b data-status=s.status>{s.status}</b></div><p>{s.progress(r)}</p>{contents}{content}}
        .into_any()
}

fn empty() -> AnyView {
    view! {<div class="card"><p class="state" data-tone="empty">"No Data Recorded"</p></div>}.into_any()
}

/// A value with its unit muted after it, both in the font and size around them.
pub fn quantity(value: &Quantity) -> AnyView {
    let spans = value.spans().iter().map(|span| {
        if span.unit {
            view! {<span class="unit">{span.text.clone()}</span>}.into_any()
        } else if span.verbatim {
            span.text.clone().into_any()
        } else {
            format::compact_decimal(&span.text).into_any()
        }
    });
    spans.collect_view().into_any()
}

/// A row with a value that a click, or Enter while it has the keyboard, copies in full. "Copied"
/// then shows for a moment in the place of the tooltip with the full text.
fn copyable((label, value): (String, Quantity)) -> AnyView {
    let full = value.to_string();
    let said = RwSignal::new(false);
    let spoken = format!("Copy {full}");
    let copied = full.clone();
    let copy = move || {
        let written = JsFuture::from(window().navigator().clipboard().write_text(&copied));
        leptos::task::spawn_local(async move {
            if written.await.is_ok() {
                said.set(true);
                set_timeout(move || said.set(false), Duration::from_millis(1200));
            }
        });
    };
    let enter = copy.clone();
    let name = label.clone();
    view! {
        <tr class="copyable" tabindex="0" aria-label=spoken on:click=move|_|copy()
            on:keydown=move|ev|if ev.key()=="Enter"{enter()}>
            <td title=name>{label}</td>
            <td title=move||(!said.get()).then(||full.clone())>{quantity(&value)}{move||said.get().then(||view!{<span class="copied" role="status">"Copied"</span>})}</td>
        </tr>
    }
    .into_any()
}

fn pairs(rows: Vec<(String, Quantity)>) -> AnyView {
    if rows.is_empty() {
        return empty();
    }
    let body = rows.into_iter().map(copyable).collect_view();
    view! {<div class="card"><table><thead><tr><th>"Name"</th><th>"Value"</th></tr></thead><tbody>{body}</tbody></table></div>}.into_any()
}

fn paged(count: usize, columns: usize, render: impl Fn(usize) -> AnyView + Send + Sync + 'static) -> AnyView {
    if count == 0 {
        return empty();
    }
    const LIMIT: usize = 40;
    let page = RwSignal::new(0usize);
    let pages = count.div_ceil(LIMIT);
    let printing = printing();
    view! {
        {move||{
            let start=page.get()*LIMIT;
            let range=if printing.get(){0..count}else{start..count.min(start+LIMIT)};
            range.map(&render).collect_view()
        }}
        {(pages>1).then(||{let controls=view!{<div class="pager">
            <button disabled=move||page.get()==0 on:click=move|_|page.update(|p|*p-=1)>"‹ Previous"</button>
            {move||page.get()+1}" / "{pages}
            <button disabled=move||page.get()+1==pages on:click=move|_|page.update(|p|*p+=1)>"Next ›"</button>
        </div>};
        if columns==0{controls.into_any()}else{view!{<tr><td colspan=columns>{controls}</td></tr>}.into_any()}
        })}
    }
    .into_any()
}

fn table<V: Into<Quantity>>(head: &[&str], rows: Vec<Vec<V>>) -> AnyView {
    if rows.is_empty() {
        return empty();
    }
    let headings = head.iter().map(|h| view! {<th>{h.to_string()}</th>}).collect_view();
    let rows: Vec<Vec<Quantity>> = rows.into_iter().map(|row| row.into_iter().map(Into::into).collect()).collect();
    let columns = head.len();
    let body = paged(rows.len(), columns, move |i| {
        // A Row of One Cell Under Several Columns Says More About the Row Above.
        if let ([note], true) = (&rows[i][..], columns > 1) {
            return view! {<tr><td class="note" colspan=columns>{quantity(note)}</td></tr>}.into_any();
        }
        view! {<tr>{rows[i].iter().map(|v|view!{<td title=v.to_string()>{quantity(v)}</td>}).collect_view()}</tr>}.into_any()
    });
    view! {<div class="card"><table><thead><tr>{headings}</tr></thead><tbody>{body}</tbody></table></div>}.into_any()
}

fn trace(r: Saved, s: Page, scope: Option<&EvidenceScope>) -> AnyView {
    let groups = r.trace(s, scope);
    if groups.is_empty() {
        return view! {<div class="card"><p class="state" data-tone="empty">"No Traceability Recorded"</p></div>}.into_any();
    }
    // Masonry: each authored section is its own table, flowing into balanced columns.
    // Each section is its own small card of Parameter / Value rows.
    let cards = groups
        .into_iter()
        .map(|(name, rows)| {
            let body = rows.into_iter().map(copyable).collect_view();
            view! {<div class="card trace"><h4>{name}</h4><table><tbody>{body}</tbody></table></div>}
        })
        .collect_view();
    view! {<div class="masonry">{cards}</div>}.into_any()
}

fn log(r: Saved, s: Page, scope: Option<&EvidenceScope>) -> AnyView {
    let query = RwSignal::new(String::new());
    let all = r.records(s, scope);
    view!{<input type="search" placeholder="Search Records" on:input=move|ev|query.set(event_target_value(&ev).to_lowercase())/>
    <div class="card">{move||{
        let filter=query.get();
        let rows:Vec<_>=all.iter().copied().filter(|v|filter.is_empty()||report::matches_record(v,&filter)||r.record_label(v).to_lowercase().contains(&filter)).collect();
        if rows.is_empty(){return view!{<div class="card"><p class="state" data-tone="empty">"No Records Match the Filters"</p></div>}.into_any()}
        paged(rows.len(),0,move|i|{
            let row=rows[i];
            let opened=RwSignal::new(false);
            view!{<details><summary on:click=move|_|opened.set(true)><small>{report::date(row.timestamp)}" · "{records::level(row)}</small>{r.record_label(row)}</summary>
                {move||opened.get().then(||record(r.record_details(row)))}</details>}.into_any()
        })
    }}</div>}.into_any()
}

/// One record in full, laid out as in the app: what it says, when and where, then its fields
/// beside those of the previous record of its type.
fn record(details: dokime_presentation::records::Details) -> AnyView {
    let text = [details.description, details.message].into_iter().filter(|s| !s.is_empty()).map(|s| view! {<p>{s}</p>}).collect_view();
    let context =
        details.context.into_iter().map(|(label, value)| view! {<div><dt>{label}</dt><dd>{quantity(&value)}</dd></div>}).collect_view();
    let compared = details.compared;
    let rows = details
        .fields
        .into_iter()
        .map(|f| {
            let compare =
                compared.then(|| view! {<td title=f.previous.to_string()>{quantity(&f.previous)}</td><td>{quantity(&f.change)}</td>});
            view! {<tr data-changed=(!f.change.is_empty()).to_string()><td>{f.label}<small>{f.description}</small></td>
            <td title=f.value.to_string()>{quantity(&f.value)}</td>{compare}</tr>}
        })
        .collect::<Vec<_>>();
    let fields = (!rows.is_empty()).then(|| {
        let compare = compared.then(|| view! {<th>"Previous"</th><th>"Change"</th>});
        view! {<table><thead><tr><th>"Field"</th><th>"Value"</th>{compare}</tr></thead><tbody>{rows}</tbody></table>}
    });
    view! {<div class="record">{text}<dl>{context}</dl>{fields}</div>}.into_any()
}

type Files = StoredValue<std::collections::HashMap<&'static str, report::Artifact<'static>>>;

fn files(r: Saved, s: Page, scope: Option<&EvidenceScope>, gallery: bool) -> AnyView {
    let items = r.artifacts(s, scope);
    let count = items.len();
    let (tree, media) = artifacts::tree(items.iter().map(|a| a.metadata));
    let media_count = media.len();
    let files = StoredValue::new(items.into_iter().map(|a| (a.metadata.artifact_id.as_str(), a)).collect());
    let gallery = RwSignal::new(gallery);
    view! {
        <div class="card browser">
            <div class="tabs">
                <button class:active=move||!gallery.get() on:click=move|_|gallery.set(false)>"Files "{count}</button>
                <button class:active=move||gallery.get() on:click=move|_|gallery.set(true)>"Media "{media_count}</button>
            </div>
            <div class="body" hidden=move||gallery.get()>{folder(r,files,tree)}</div>
            <div class="body gallery" hidden=move||!gallery.get()>
                {paged(media_count,0,move|i|file(r,files,&media[i].artifact_id,None))}
            </div>
        </div>
    }
    .into_any()
}

fn folder(r: Saved, files: Files, tree: artifacts::Folder<'static>) -> AnyView {
    let children = tree
        .folders
        .into_iter()
        .map(|(name, child)| {
            view! {
                <details><summary>{name}</summary>{lazy(move||folder(r,files,child))}</details>
            }
        })
        .collect_view();
    let rows = (!tree.files.is_empty()).then(|| {
        paged(tree.files.len(), 0, move |i| {
            let (name, metadata) = &tree.files[i];
            file(r, files, &metadata.artifact_id, Some(name.clone()))
        })
    });
    view! {{children}{rows}}.into_any()
}

fn file(r: Saved, files: Files, id: &'static str, filename: Option<String>) -> AnyView {
    lazy(move || {
        files.with_value(|items| {
            let a = &items[id];
            let kind = if filename.is_some() { None } else { a.kind };
            let name = filename.unwrap_or_else(|| a.name.clone());
            let size = artifacts::size(a.metadata.size_bytes);
            let caption = &a.metadata.caption;
            let alt = if caption.is_empty() { name.clone() } else { caption.clone() };
            let caption = (!caption.is_empty()).then(|| view! {<p class="caption">{caption.clone()}</p>});
            let Some(index) = a.index else {
                return view! {<div class="file">{name}" · "{size}" · Unavailable"{caption}</div>}.into_any();
            };
            let chunks = js_sys::Array::new();
            for read in &r.capture.files[index].reads {
                chunks.push(&js_sys::Uint8Array::from(read.data.as_slice()));
            }
            let options = web_sys::BlobPropertyBag::new();
            options.set_type(&a.mime);
            let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&chunks, &options).unwrap();
            let url = web_sys::Url::create_object_url_with_blob(&blob).unwrap();
            let cleanup = url.clone();
            on_cleanup(move || {
                let _ = web_sys::Url::revoke_object_url(&cleanup);
            });
            let preview = match kind {
                Some("image") => view! {<img src=url.clone() alt=alt/>}.into_any(),
                Some("video") => view! {<video controls src=url.clone()/>}.into_any(),
                Some("audio") => view! {<audio controls src=url.clone()/>}.into_any(),
                _ => ().into_any(),
            };
            view! {<div class="file">{preview}<a href=url download=name.clone()>{name.clone()}</a>" · "{size}{caption}</div>}.into_any()
        })
    })
}

fn nodes(r: Saved, s: Page, window: RwSignal<Option<f64>>, items: Vec<Node<'static>>, widths: &[u32]) -> AnyView {
    let cursor = canvas::Cursor::default();
    let tracks = if widths.is_empty() { 12 } else { widths.len() as u32 };
    let grid = report::grid(widths);
    let children=items.into_iter().filter_map(|node|{
        let style=report::span(&node,tracks);
        let body=match node {
            Node::Section{metadata,loading,unavailable,children,..}=>{
                let message=unavailable.or(loading.then_some("Section Unavailable"));
                let inner=nodes(r,s,window,children,&[]);
                view!{<details class="group"><summary><h3>{metadata.label.as_str()}</h3><small>{metadata.description.as_str()}</small></summary>{message}{inner}</details>}.into_any()
            }
            Node::Grid{layout,children}=>nodes(r,s,window,children,&layout.widths),
            Node::Card{source,binding,rows,groups,..}=>{
                let kind=source.body.as_ref()?.kind.as_ref()?;
                let result=binding.result.as_ref()?.kind.as_ref()?;
                // Every card, plots included, heads with its title and its declared description muted beneath.
                let title=report::label(&binding.metadata);
                let description=binding.metadata.as_ref().map(|m|m.description.clone()).filter(|d|!d.is_empty());
                // A plot's description sits under its chart; other cards keep it under the title.
                let (description,plot_description)=if matches!(kind,Body::Owner(o) if o.kind()==DocumentCardKind::Plot){(None,description)}else{(description,None)};
                let body=lazy(move||match (result,kind){
                    (Binding::Failure(f),_)=>view!{<aside>{f.message.as_str()}</aside>}.into_any(),
                    (Binding::Pending(_),_)=>"Data Unavailable".into_any(),
                    (_,Body::Markdown(text))=>view!{<div class="text" inner_html=report::markdown(text)></div>}.into_any(),
                    (_,Body::Table(_))=>{
                        let (head,values)=report::table(&rows);
                        table(&head.iter().map(String::as_str).collect::<Vec<_>>(),values)
                    }
                    (_,Body::Summary(_))=>groups.into_iter().map(|g|view!{
                        <h4>{report::label(&g.group.metadata)}</h4><div class="tiles">{g.tiles.into_iter().map(|t|view!{
                            <div title=t.detail data-state=i32::from(t.state)><small>{t.label}</small><strong title=t.text.to_string()>{quantity(&t.text)}</strong></div>
                        }).collect_view()}</div>
                    }).collect_view().into_any(),
                    (_,Body::Owner(owner))=>{
                        let scope=source.scope.as_ref();
                        match owner.kind() {
                            DocumentCardKind::Records=>return log(r,s,scope),
                            DocumentCardKind::Artifacts|DocumentCardKind::Media=>return files(r,s,scope,owner.kind()==DocumentCardKind::Media),
                            DocumentCardKind::Traceability=>return trace(r,s,scope),
                            _=>()
                        }
                        let theme=canvas::theme();
                        let def=match result{Binding::Plot(p)=>Some(p),_=>owner.plot.as_ref()};
                        match def.ok_or_else(||"Plot Unavailable".to_string()).and_then(|d|report::chart(s.notes(r),s.execution,r.capture.plots.as_ref(),d,owner.plot_id.as_deref(),&theme)){
                            Ok(chart)=>{
                                canvas::plot(chart,theme,cursor,window,plot_description.clone())
                            }
                            Err(e)=>{
                                // The same states as the app's plot placeholder; a sealed run never waits.
                                let (state,text)=dokime_presentation::plots::placeholder::placeholder(Some(&e),false);
                                let tone=match state{dokime_presentation::plots::placeholder::Placeholder::Failed=>"failed",_=>"empty"};
                                view!{<p class="state plot" data-tone=tone>{text}</p>}.into_any()
                            }
                        }
                    }
                });
                view!{<article><header class="title"><h3>{title}</h3>{description.map(|d|view!{<small>{d}</small>})}</header>{body}</article>}.into_any()
            }
        };
        Some(view!{<div style=style>{body}</div>})
    }).collect_view();
    view! {<div class="grid" style:grid-template-columns=grid>{children}</div>}.into_any()
}
