// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{FileValue, Files, Kind, Parameter, Value, media_type, parameter_expression};
use crate::testing::{act, connected, open};
use dokime_sdk::{Metadata, ParameterExpression, ValueType};
use gpui_kit::{AppContext, TestAppContext, Window, test::TestWindowExt};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn parameter(id: &str, label: &str, default: Option<&str>) -> Parameter {
    Parameter {
        metadata: Some(Metadata {
            identifier: id.into(),
            label: label.into(),
            ..Default::default()
        }),
        r#type: ValueType::File as i32,
        required: true,
        expression: default.map(|name| ParameterExpression {
            kind: Some(parameter_expression::Kind::Literal(Value {
                kind: Some(Kind::File(FileValue {
                    name: name.into(),
                    size_bytes: 2048,
                    ..Default::default()
                })),
            })),
        }),
        ..Default::default()
    }
}

fn shown(w: &Window, text: &str) -> bool {
    gpui_kit::base::test_support::texts(w).into_iter().any(|s| s.visible() && s.text() == text)
}

#[test]
fn an_unknown_extension_takes_the_type_the_parameter_asks_for() {
    let allowed = ["text/*".to_owned(), "application/x-project".to_owned()];
    assert_eq!(media_type(Path::new("a.XML"), &allowed), "application/xml");
    assert_eq!(media_type(Path::new("a.csv"), &allowed), "text/csv");
    assert_eq!(media_type(Path::new("a.stkproj"), &allowed), "application/x-project");
    assert_eq!(media_type(Path::new("a"), &[]), "application/octet-stream");
}

#[gpui_kit::test]
fn a_file_is_replaced_and_reset(cx: &mut TestAppContext) {
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let chosen = dir.path().join("bench.xml");
    std::fs::write(&chosen, b"<bench/>").unwrap();
    let (_, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    let parameters = [parameter("project", "Project File", Some("project.xml")), parameter("limits", "Limits", None)];
    let (handle, view) =
        open(cx, |_, cx| Host(cx.new(|_| Files::new(session.clone(), "suite".into(), "template".into(), parameters.into_iter()))));
    let files = view.read_with(cx, |v, _| v.0.clone());
    act(handle, cx, |w, cx| {
        assert!(shown(w, "project.xml · 2 KiB · Default"));
        assert!(shown(w, "Required"));
        assert!(w.within("file-project").try_find(("download", 0usize)).is_some());
        assert!(w.within("file-limits").try_find(("download", 1usize)).is_none());
        assert!(w.try_find(("reset-file", 0usize)).is_none());
        assert_eq!(files.read(cx).values().unwrap_err(), "Upload Limits.");
    });
    files.update(cx, |f, cx| {
        f.upload(0, chosen.clone(), cx);
        f.upload(1, chosen, cx)
    });
    let start = Instant::now();
    while files.read_with(cx, |f, _| f.uploading()) {
        assert!(start.elapsed() < Duration::from_secs(25));
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
    }
    act(handle, cx, |w, cx| {
        assert!(shown(w, "bench.xml · 8 B · Uploaded"));
        let values = files.read(cx).values().unwrap();
        assert_eq!(values.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["project", "limits"]);
        w.click(("reset-file", 0usize), cx);
    });
    act(handle, cx, |w, cx| {
        assert!(shown(w, "project.xml · 2 KiB · Default"));
        assert_eq!(files.read(cx).values().unwrap().len(), 1);
    });
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

struct Host(gpui_kit::Entity<Files>);

impl gpui_kit::Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        Files::render(&self.0, &[0, 1], None, false, cx)
    }
}
