// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{
    ActiveTheme, Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    switch::Switch,
    v_flex,
};
use dokime_client_internal::{RegisteredSelectionParametersEntry, SelectionValues};
use dokime_presentation::format;
use dokime_sdk::{Parameter, Value, ValueList, ValueType, parameter_expression, value::Kind};
use gpui_kit::*;

pub struct Editor(Vec<(Parameter, Entity<InputState>)>);

impl Editor {
    pub fn new(parameters: &[Parameter], window: &mut Window, cx: &mut App) -> Self {
        Self(
            parameters
                .iter()
                .cloned()
                .map(|p| {
                    let hint = match p.expression.as_ref().and_then(|e| e.kind.as_ref()) {
                        Some(parameter_expression::Kind::Literal(v)) => format!("Default · {}", format::value(v, None)),
                        Some(_) => "Use Template Default".into(),
                        None if p.required => "Required".into(),
                        None => "Optional".into(),
                    };
                    (p, cx.new(|cx| InputState::new(window, cx).placeholder(hint)))
                })
                .collect(),
        )
    }
    pub(crate) fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        self.0.iter().map(|(_, input)| input)
    }
    /// The parameter fields in `columns` columns. Each field stacks its label, its control (a
    /// switch for flags) and a hint line, so controls line up whatever the label's length.
    pub(crate) fn render(&self, error: Option<(&str, &str)>, busy: bool, columns: u16, cx: &App) -> Div {
        div().grid().grid_cols(columns).gap_x_6().gap_y_4().children(self.0.iter().enumerate().map(|(i, (p, input))| {
            let flag = p.r#type() == ValueType::Boolean && p.choices.is_empty();
            let mut hints = if flag { vec![] } else { format::parameter_choices(p) };
            if let Some((_, hint)) = format::expansion(p) {
                hints.push(hint.into())
            }
            if let Some(min) = p.min {
                hints.push(format!("Minimum {min}"))
            }
            if let Some(max) = p.max {
                hints.push(format!("Maximum {max}"))
            }
            let raw = input.read(cx).value().trim().to_lowercase();
            let mut reset = div().w_8().flex_shrink_0();
            if !raw.is_empty() {
                let input = input.clone();
                reset = reset.child(
                    Button::new(("reset", i))
                        .min_h(crate::settings_page::control_height(cx))
                        .small()
                        .ghost()
                        .disabled(busy)
                        .icon(Icon::empty().path("icons/undo-2.svg"))
                        .tooltip("Reset to Default")
                        .on_click(move |_, w, cx| input.update(cx, |s, cx| s.set_value("", w, cx))),
                );
            }
            let unit = format::symbol(&p.unit);
            let label = h_flex()
                .gap_1()
                .text_sm()
                .child(div().min_w_0().line_clamp(2).child(label(p)))
                .children((!unit.is_empty()).then(|| div().flex_none().text_color(cx.theme().muted_foreground).child(unit)));
            let field = if flag {
                let fallback = matches!(
                    p.expression.as_ref().and_then(|e| e.kind.as_ref()),
                    Some(parameter_expression::Kind::Literal(Value { kind: Some(Kind::Boolean(true)), .. }))
                );
                let on = match raw.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => fallback,
                };
                let input = input.clone();
                let switch = Switch::new(("flag", i)).checked(on).disabled(busy).on_change(move |on: &bool, w, cx| {
                    let on = *on;
                    input.update(cx, |s, cx| {
                        s.set_value(
                            if on == fallback {
                                ""
                            } else if on {
                                "true"
                            } else {
                                "false"
                            },
                            w,
                            cx,
                        )
                    })
                });
                // The switch sits where a text field's box would, under the label.
                v_flex().gap_1().child(label).child(
                    h_flex()
                        .min_h(crate::settings_page::control_height(cx))
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(switch))
                        .child(reset),
                )
            } else {
                v_flex().gap_1().child(label).child(
                    h_flex()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(input).min_h(crate::settings_page::control_height(cx)).disabled(busy)),
                        )
                        .child(reset),
                )
            };
            field
                .min_w_0()
                .children(
                    error
                        .filter(|(id, _)| p.metadata.as_ref().is_some_and(|m| m.identifier == *id))
                        .map(|(_, e)| div().text_sm().text_color(cx.theme().danger).child(e.to_owned())),
                )
                // Every field keeps its hint line, empty or not, so rows line up across columns.
                .child(div().min_h(rems(1.)).text_xs().text_color(cx.theme().muted_foreground).child(hints.join(" · ")))
        }))
    }
    pub(crate) fn overrides(&self, cx: &App) -> std::collections::BTreeMap<String, crate::settings::Value> {
        self.0
            .iter()
            .filter_map(|(p, input)| {
                let raw = input.read(cx).value().to_string();
                if raw.trim().is_empty() {
                    return None;
                }
                Some((
                    p.metadata.as_ref()?.identifier.clone(),
                    crate::settings::Value {
                        raw,
                        value_type: type_name(p),
                        unit: (!p.unit.is_empty()).then(|| p.unit.clone()),
                    },
                ))
            })
            .collect()
    }
    pub(crate) fn restore(&self, values: &std::collections::BTreeMap<String, crate::settings::Value>, window: &mut Window, cx: &mut App) {
        for (p, input) in &self.0 {
            if let Some(value) = p.metadata.as_ref().and_then(|m| values.get(&m.identifier))
                && value.value_type == type_name(p)
                && value.unit.as_deref().unwrap_or_default() == p.unit
                && input.read(cx).value().is_empty()
            {
                input.update(cx, |s, cx| s.set_value(value.raw.clone(), window, cx));
            }
        }
    }
    pub fn values(&self, cx: &App) -> Result<Vec<RegisteredSelectionParametersEntry>, String> {
        let mut entries = vec![];
        for (p, input) in &self.0 {
            let raw = input.read(cx).value();
            if raw.trim().is_empty() {
                if p.required && p.expression.is_none() {
                    return Err(format!("Enter {}.", label(p)));
                }
                continue;
            }
            let values = parse(p, raw.trim()).ok_or_else(|| format!("Check the value for {}.", label(p)))?;
            entries.push(RegisteredSelectionParametersEntry {
                key: p.metadata.as_ref().ok_or("Missing parameter definition.")?.identifier.clone(),
                value: Some(SelectionValues { values }),
            });
        }
        Ok(entries)
    }
}

fn type_name(p: &Parameter) -> String {
    match p.r#type() {
        ValueType::UnsignedInteger => "unsigned".into(),
        ValueType::List => format!("list-{}", p.element_type().as_str_name()),
        ty => ty.as_str_name().trim_start_matches("VALUE_TYPE_").to_lowercase(),
    }
}

pub(crate) fn label(p: &Parameter) -> String {
    p.metadata.as_ref().map_or("Parameter", |m| &m.label).to_owned()
}

fn parse(p: &Parameter, raw: &str) -> Option<Vec<Value>> {
    let list = p.r#type() == ValueType::List;
    let ty = if list { p.element_type() } else { p.r#type() };
    let numeric = matches!(ty, ValueType::Integer | ValueType::UnsignedInteger | ValueType::Number);
    let expanded = matches!(
        p.expansion.as_ref().and_then(|e| e.kind.as_ref()),
        Some(dokime_sdk::parameter_expansion::Kind::Cartesian(_) | dokime_sdk::parameter_expansion::Kind::Zip(_))
    );
    if list && expanded {
        let candidates: Vec<Vec<serde_json::Value>> = serde_json::from_str(raw).ok()?;
        if candidates.is_empty() || !valid_size(p, candidates.len()) {
            return None;
        }
        let mut single = p.clone();
        single.expansion = None;
        single.min_items = None;
        single.max_items = None;
        return candidates.into_iter().map(|items| parse(&single, &serde_json::to_string(&items).ok()?)?.pop()).collect();
    }
    let mut tokens = if (list || expanded) && raw.starts_with('[') {
        serde_json::from_str::<Vec<serde_json::Value>>(raw)
            .ok()?
            .into_iter()
            .map(|v| match v {
                serde_json::Value::String(s) => Some(s),
                serde_json::Value::Number(_) | serde_json::Value::Bool(_) => Some(v.to_string()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?
    } else if list || expanded {
        raw.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
    } else {
        vec![raw.to_owned()]
    };
    if numeric && (raw.contains("..") || raw.ends_with(')')) {
        tokens = range(raw)?;
    }
    if list && !valid_size(p, tokens.len()) || !list && (tokens.is_empty() || !expanded && tokens.len() != 1) {
        return None;
    }
    let values = tokens
        .iter()
        .map(|s| {
            let kind = match ty {
                ValueType::Integer => Kind::Integer(s.parse().ok()?),
                ValueType::UnsignedInteger => Kind::UnsignedInteger(s.parse().ok()?),
                ValueType::Number => Kind::Number(s.parse().ok()?),
                ValueType::Boolean => Kind::Boolean(match s.to_lowercase().as_str() {
                    "true" | "1" | "yes" => true,
                    "false" | "0" | "no" => false,
                    _ => return None,
                }),
                ValueType::Text => Kind::Text(s.clone()),
                _ => return None,
            };
            let v = Value { kind: Some(kind) };
            if numeric {
                let n = format::numeric(&v)?;
                if p.min.is_some_and(|m| n < m) || p.max.is_some_and(|m| n > m) {
                    return None;
                }
            }
            (p.choices.is_empty() || p.choices.contains(&v)).then_some(v)
        })
        .collect::<Option<Vec<_>>>()?;
    if list {
        Some(vec![Value {
            kind: Some(Kind::List(ValueList { values })),
        }])
    } else {
        Some(values)
    }
}

fn valid_size(p: &Parameter, n: usize) -> bool {
    p.min_items.is_none_or(|min| n >= min as usize) && p.max_items.is_none_or(|max| n <= max as usize)
}

fn range(raw: &str) -> Option<Vec<String>> {
    let (mode, args) = if let Some((name, args)) = raw.split_once('(') {
        (name, args.strip_suffix(')')?.to_owned())
    } else {
        ("inclusive", raw.replace("..", ",").replace(':', ","))
    };
    let a = args.split(',').map(|s| s.trim().parse::<f64>().ok()).collect::<Option<Vec<_>>>()?;
    if !(2..=3).contains(&a.len()) || a.iter().any(|n| !n.is_finite() || n.abs() > 9007199254740991.) {
        return None;
    }
    let span = a[1] - a[0];
    let third = a.get(2).copied().unwrap_or(1.);
    let (count, step) = match mode {
        "linspace" if a.len() == 3 && third.fract() == 0. => (third, span / (third - 1.).max(1.)),
        "inclusive" if third != 0. => ((span / third + 1e-10).floor() + 1., third),
        "arange" if third != 0. => ((span / third - 1e-10).ceil(), third),
        _ => return None,
    };
    if !(1.0..=10000.).contains(&count) {
        return None;
    }
    Some((0..count as usize).map(|i| (a[0] + i as f64 * step).to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::{Kind, Parameter, ValueType, parse, range};
    #[test]
    fn single_text_preserves_commas() {
        let p = Parameter {
            r#type: ValueType::Text as i32,
            ..Default::default()
        };
        assert_eq!(parse(&p, "A, B").unwrap()[0].kind, Some(Kind::Text("A, B".into())));
    }
    #[test]
    fn bounds_sweeps_and_preserves_integer_precision() {
        assert_eq!(range("3..1:-1").unwrap(), ["3", "2", "1"]);
        assert_eq!(range("arange(1,3)").unwrap(), ["1", "2"]);
        assert!(range("linspace(0,1,10001)").is_none());
        let p = Parameter {
            r#type: ValueType::UnsignedInteger as i32,
            ..Default::default()
        };
        assert_eq!(parse(&p, "18446744073709551615").unwrap()[0].kind, Some(Kind::UnsignedInteger(u64::MAX)));
    }
}
