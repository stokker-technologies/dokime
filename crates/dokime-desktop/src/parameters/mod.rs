// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{
    ActiveTheme,
    input::{Input, InputState},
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
    pub fn render(&self, cx: &App) -> Div {
        v_flex().gap_3().children(self.0.iter().map(|(p, input)| {
            let mut hints = format::parameter_choices(p);
            if let Some(min) = p.min {
                hints.push(format!("Minimum {min}"))
            }
            if let Some(max) = p.max {
                hints.push(format!("Maximum {max}"))
            }
            let label = label(p);
            v_flex()
                .gap_1()
                .child(crate::components::form_row(label, div().w_64().child(Input::new(input))))
                .children((!hints.is_empty()).then(|| div().text_xs().text_color(cx.theme().muted_foreground).child(hints.join(" · "))))
        }))
    }
    pub fn values(&self, cx: &App) -> Result<Vec<RegisteredSelectionParametersEntry>, String> {
        let mut entries = vec![];
        for (p, input) in &self.0 {
            let raw = input.read(cx).value(cx);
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

fn label(p: &Parameter) -> String {
    format::unit(p.metadata.as_ref().map_or("Parameter", |m| &m.label), &p.unit)
}

fn parse(p: &Parameter, raw: &str) -> Option<Vec<Value>> {
    let list = p.r#type() == ValueType::List;
    let ty = if list { p.element_type() } else { p.r#type() };
    let numeric = matches!(ty, ValueType::Integer | ValueType::UnsignedInteger | ValueType::Number);
    let mut tokens = raw.split(',').map(|s| s.trim().to_owned()).collect::<Vec<_>>();
    if numeric && (raw.contains("..") || raw.ends_with(')')) {
        tokens = range(raw)?;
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
            if let Some(n) = format::numeric(&v)
                && (!n.is_finite() || p.min.is_some_and(|m| n < m) || p.max.is_some_and(|m| n > m))
            {
                return None;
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
    use super::*;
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
