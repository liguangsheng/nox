use std::{collections::BTreeMap, fmt, rc::Rc};

use crate::{JsonValue, Value};

const MAX_DEPTH: usize = 128;
const MAX_VALUES: usize = 1_000_000;

#[derive(Debug, PartialEq, Eq)]
enum Limit {
    Cycle,
    Depth,
    Count,
}

impl Limit {
    fn label(&self) -> &'static str {
        match self {
            Self::Cycle => "cycle",
            Self::Depth => "value depth limit",
            Self::Count => "value output limit",
        }
    }

    fn json_error(&self) -> String {
        match self {
            Self::Cycle => "cannot serialize cyclic value to JSON",
            Self::Depth => "JSON output nesting limit exceeded",
            Self::Count => "JSON output value count limit exceeded",
        }
        .into()
    }
}

struct Walk {
    path: Vec<*const ()>,
    remaining: usize,
}

impl Walk {
    fn new() -> Self {
        Self {
            path: Vec::new(),
            remaining: MAX_VALUES,
        }
    }

    fn count(&mut self, depth: usize) -> Result<(), Limit> {
        self.remaining = self.remaining.checked_sub(1).ok_or(Limit::Count)?;
        if depth > MAX_DEPTH {
            return Err(Limit::Depth);
        }
        Ok(())
    }

    fn visit<T>(
        &mut self,
        value: &Value,
        depth: usize,
        visit: impl FnOnce(&mut Self) -> T,
    ) -> Result<T, Limit> {
        self.count(depth)?;
        // Every back edge passes through a mutable collection.
        let key = match value {
            Value::Array(value) => Rc::as_ptr(value).cast(),
            Value::Map(value) => Rc::as_ptr(value).cast(),
            _ => return Ok(visit(self)),
        };
        if self.path.contains(&key) {
            return Err(Limit::Cycle);
        }
        self.path.push(key);
        let result = visit(self);
        self.path.pop();
        Ok(result)
    }

    fn json_children(&mut self, value: &JsonValue, depth: usize) -> Result<(), Limit> {
        let mut visit_child = |child| {
            self.count(depth + 1)?;
            self.json_children(child, depth + 1)
        };
        match value {
            JsonValue::Array(values) => values.iter().try_for_each(&mut visit_child),
            JsonValue::Object(entries) => entries.values().try_for_each(&mut visit_child),
            _ => Ok(()),
        }
    }
}

pub(super) fn display(value: &Value, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    display_value(value, f, &mut Walk::new(), 0)
}

fn display_value(
    value: &Value,
    f: &mut fmt::Formatter<'_>,
    walk: &mut Walk,
    depth: usize,
) -> fmt::Result {
    walk.visit(value, depth, |walk| {
        let child = depth + 1;
        match value {
            Value::Null => f.write_str("null"),
            Value::Bool(value) => write!(f, "{value}"),
            Value::Int(value) => write!(f, "{value}"),
            Value::Float(value) => write!(f, "{value}"),
            Value::String(value) => f.write_str(value),
            Value::Json(value) => match walk.json_children(value, depth) {
                Ok(()) => write!(f, "{value}"),
                Err(limit) => write!(f, "<{}>", limit.label()),
            },
            Value::Array(array) => {
                f.write_str("[")?;
                array.with_elements(|elements| {
                    display_items(elements, f, walk, |value, f, walk| {
                        display_value(value, f, walk, child)
                    })
                })?;
                f.write_str("]")
            }
            Value::Tuple(tuple) => {
                f.write_str("(")?;
                display_items(tuple.elements(), f, walk, |value, f, walk| {
                    display_value(value, f, walk, child)
                })?;
                f.write_str(")")
            }
            Value::Map(map) => {
                f.write_str("{")?;
                map.with_entries(|entries| {
                    display_items(entries, f, walk, |(key, value), f, walk| {
                        write!(f, "\"{key}\": ")?;
                        display_value(value, f, walk, child)
                    })
                })?;
                f.write_str("}")
            }
            Value::Record(record) => {
                write!(f, "{} {{", record.name())?;
                display_items(record.fields(), f, walk, |(key, value), f, walk| {
                    write!(f, "{key}: ")?;
                    display_value(value, f, walk, child)
                })?;
                f.write_str("}")
            }
            Value::Option(option) => match option.payload() {
                Some(payload) => display_payload("some", payload, f, walk, child),
                None => f.write_str("none"),
            },
            Value::Result(result) => display_payload(
                if result.is_ok() { "ok" } else { "err" },
                result.payload(),
                f,
                walk,
                child,
            ),
            Value::Enum(value) => {
                write!(f, "{}.", value.name())?;
                match value.payload() {
                    Some(payload) => display_payload(value.variant(), payload, f, walk, child),
                    None => f.write_str(value.variant()),
                }
            }
            Value::Task(task) => write!(f, "<task {}>", task.payload_type()),
            Value::Function(function) => write!(f, "<fn {}>", function.name),
        }
    })
    .unwrap_or_else(|limit| write!(f, "<{}>", limit.label()))
}

fn display_items<T>(
    items: impl IntoIterator<Item = T>,
    f: &mut fmt::Formatter<'_>,
    walk: &mut Walk,
    mut display: impl FnMut(T, &mut fmt::Formatter<'_>, &mut Walk) -> fmt::Result,
) -> fmt::Result {
    for (index, item) in items.into_iter().enumerate() {
        if index != 0 {
            f.write_str(", ")?;
        }
        if walk.remaining == 0 {
            return write!(f, "<{}>", Limit::Count.label());
        }
        display(item, f, walk)?;
    }
    Ok(())
}

fn display_payload(
    tag: &str,
    payload: &Value,
    f: &mut fmt::Formatter<'_>,
    walk: &mut Walk,
    depth: usize,
) -> fmt::Result {
    write!(f, "{tag}(")?;
    display_value(payload, f, walk, depth)?;
    f.write_str(")")
}

impl TryFrom<&Value> for JsonValue {
    type Error = String;

    fn try_from(value: &Value) -> Result<Self, Self::Error> {
        encode_json(value, &mut Walk::new(), 0)
    }
}

fn encode_json(value: &Value, walk: &mut Walk, depth: usize) -> Result<JsonValue, String> {
    walk.visit(value, depth, |walk| {
        let child = depth + 1;
        match value {
            Value::Null => Ok(JsonValue::Null),
            Value::Bool(value) => Ok(JsonValue::Bool(*value)),
            Value::Int(value) => Ok(JsonValue::from_i64(*value)),
            Value::Float(value) if value.is_finite() => Ok(JsonValue::Number(*value)),
            Value::Float(_) => Err("JSON number is not finite".into()),
            Value::String(value) => Ok(JsonValue::String(value.to_string())),
            Value::Json(value) => {
                walk.json_children(value, depth)
                    .map_err(|limit| limit.json_error())?;
                Ok(value.as_ref().clone())
            }
            Value::Array(array) => {
                array.with_elements(|elements| encode_json_items(elements, walk, child))
            }
            Value::Tuple(tuple) => encode_json_items(tuple.elements(), walk, child),
            Value::Map(map) => {
                map.with_entries(|entries| encode_json_entries(entries, walk, child))
            }
            Value::Record(record) => encode_json_entries(record.fields(), walk, child),
            Value::Option(option) => match option.payload() {
                Some(payload) => encode_json(payload, walk, child),
                None => Ok(JsonValue::Null),
            },
            Value::Result(result) => encode_json_variant(
                if result.is_ok() { "ok" } else { "err" },
                result.payload(),
                walk,
                child,
            ),
            Value::Enum(value) => match value.payload() {
                Some(payload) => encode_json_variant(value.variant(), payload, walk, child),
                None => Ok(JsonValue::String(value.variant().into())),
            },
            Value::Function(_) => Err("function values cannot be serialized to JSON".into()),
            Value::Task(_) => Err("task values cannot be serialized to JSON".into()),
        }
    })
    .map_err(|limit| limit.json_error())?
}

fn encode_json_items(values: &[Value], walk: &mut Walk, depth: usize) -> Result<JsonValue, String> {
    values
        .iter()
        .map(|value| encode_json(value, walk, depth))
        .collect::<Result<_, _>>()
        .map(JsonValue::Array)
}

fn encode_json_entries(
    entries: &BTreeMap<String, Value>,
    walk: &mut Walk,
    depth: usize,
) -> Result<JsonValue, String> {
    entries
        .iter()
        .map(|(key, value)| Ok((key.clone(), encode_json(value, walk, depth)?)))
        .collect::<Result<_, _>>()
        .map(JsonValue::Object)
}

fn encode_json_variant(
    tag: &str,
    payload: &Value,
    walk: &mut Walk,
    depth: usize,
) -> Result<JsonValue, String> {
    walk.count(depth).map_err(|limit| limit.json_error())?;
    Ok(JsonValue::Object(BTreeMap::from([
        ("_variant".into(), JsonValue::String(tag.into())),
        ("payload".into(), encode_json(payload, walk, depth)?),
    ])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Record, Type};

    #[test]
    fn output_detects_back_edges_without_rejecting_shared_children() {
        let links = Value::map(Type::Record("Node".into()), BTreeMap::new());
        let node = Value::Record(Rc::new(Record::new(
            "Node".into(),
            BTreeMap::from([("links".into(), links.clone())]),
        )));
        let Value::Map(links) = links else {
            unreachable!()
        };
        links.set("parent".into(), node.clone());

        let human = node.to_string();
        let debug = format!("{node:?}");
        let json = JsonValue::try_from(&node);
        links.delete("parent");

        assert_eq!(human, "Node {links: {\"parent\": Node {links: <cycle>}}}");
        assert!(debug.contains("<cycle>"));
        assert_eq!(json.unwrap_err(), "cannot serialize cyclic value to JSON");
        let pair = Value::tuple(
            vec![Type::Record("Node".into()); 2],
            vec![node.clone(), node],
        );
        assert_eq!(pair.to_string(), "(Node {links: {}}, Node {links: {}})");
        assert_eq!(
            JsonValue::try_from(&pair).unwrap().to_string(),
            r#"[{"links":{}},{"links":{}}]"#
        );
    }

    #[test]
    fn output_bounds_depth_and_repeated_visits() {
        let mut value = Value::Null;
        for _ in 0..=MAX_DEPTH {
            value = Value::some(Type::Null, value);
        }
        assert!(value.to_string().contains("<value depth limit>"));
        assert_eq!(
            JsonValue::try_from(&value).unwrap_err(),
            "JSON output nesting limit exceeded"
        );

        let array = Value::array(Type::Int, vec![Value::Int(1), Value::Int(2)]);
        let mut walk = Walk {
            path: Vec::new(),
            remaining: 2,
        };
        assert_eq!(
            encode_json(&array, &mut walk, 0).unwrap_err(),
            "JSON output value count limit exceeded"
        );
    }
}
