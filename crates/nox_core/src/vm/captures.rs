use std::{collections::HashMap, rc::Rc};

use super::Env;
use crate::{Function, FunctionKind, GcHeap, Value};

#[derive(Default)]
pub(crate) struct Captures {
    scopes: Vec<Env>,
    next_sweep: usize,
}

impl Captures {
    pub(super) fn retain(&mut self, env: &Env) {
        let mut data = env.0.borrow_mut();
        if data.parent.is_some() && !data.retained {
            data.retained = true;
            self.scopes.push(env.clone());
        }
    }

    pub(super) fn sweep_due(&self) -> bool {
        self.scopes.len() >= self.next_sweep.max(64)
    }

    pub(super) fn sweep(&mut self, heap: &GcHeap) -> bool {
        if self.scopes.is_empty() {
            return false;
        }

        let mut graph = Graph::default();
        for env in &self.scopes {
            let id = graph.scope(env);
            graph.nodes.get_mut(&id).unwrap().internal += 1;
        }
        // A returned lambda can be held only on the VM stack or by a host.
        for function in heap.live_functions() {
            graph.function(&function, 1);
        }

        graph.mark_live();
        let before = self.scopes.len();
        self.scopes.retain(|env| graph.nodes[&address(&env.0)].live);
        self.next_sweep = self.scopes.len().saturating_mul(2).max(64);
        self.scopes.len() != before
    }
}

type Address = *const ();

fn address<T>(value: &Rc<T>) -> Address {
    Rc::as_ptr(value).cast()
}

#[derive(Default)]
struct Graph {
    nodes: HashMap<Address, Node>,
}

struct Node {
    strong: usize,
    internal: usize,
    edges: Vec<Address>,
    live: bool,
}

impl Graph {
    fn node<T>(
        &mut self,
        value: &Rc<T>,
        temporary: usize,
        children: impl FnOnce(&mut Self, Address),
    ) -> Address {
        let id = address(value);
        if let std::collections::hash_map::Entry::Vacant(entry) = self.nodes.entry(id) {
            entry.insert(Node {
                strong: Rc::strong_count(value) - temporary,
                internal: 0,
                edges: Vec::new(),
                live: false,
            });
            children(self, id);
        }
        id
    }

    fn strong_edge(&mut self, from: Address, to: Address) {
        self.nodes.get_mut(&to).unwrap().internal += 1;
        self.nodes.get_mut(&from).unwrap().edges.push(to);
    }

    fn scope(&mut self, env: &Env) -> Address {
        self.node(&env.0, 0, |graph, id| {
            let data = env.0.borrow();
            if let Some(parent) = &data.parent {
                let parent = graph.scope(parent);
                graph.strong_edge(id, parent);
            }
            for value in data.values.values() {
                graph.value_edge(id, value);
            }
        })
    }

    fn function(&mut self, function: &Rc<Function>, temporary: usize) -> Option<Address> {
        let FunctionKind::Script { env, .. } = &function.kind else {
            return None;
        };
        Some(self.node(function, temporary, |graph, id| {
            // The environment edge is weak but a reachable function needs it.
            graph
                .nodes
                .get_mut(&id)
                .unwrap()
                .edges
                .push(env.as_ptr().cast());
        }))
    }

    fn value_edge(&mut self, from: Address, value: &Value) {
        let to = match value {
            Value::Array(array) => self.node(array, 0, |g, id| {
                array.with_elements(|values| g.values(id, values));
            }),
            Value::Tuple(tuple) => self.node(tuple, 0, |g, id| g.values(id, tuple.elements())),
            Value::Map(map) => self.node(map, 0, |g, id| {
                map.with_entries(|entries| g.values(id, entries.values()));
            }),
            Value::Option(option) => self.node(option, 0, |g, id| g.values(id, option.payload())),
            Value::Result(result) => {
                self.node(result, 0, |g, id| g.value_edge(id, result.payload()))
            }
            Value::Task(task) => self.node(task, 0, |g, id| g.values(id, task.ready_payload())),
            Value::Enum(value) => self.node(value, 0, |g, id| g.values(id, value.payload())),
            Value::Record(record) => {
                self.node(record, 0, |g, id| g.values(id, record.fields().values()))
            }
            Value::Function(function) => match self.function(function, 0) {
                Some(id) => id,
                None => return,
            },
            Value::Null
            | Value::Bool(_)
            | Value::Int(_)
            | Value::Float(_)
            | Value::String(_)
            | Value::Json(_) => return,
        };
        self.strong_edge(from, to);
    }

    fn values<'a>(&mut self, from: Address, values: impl IntoIterator<Item = &'a Value>) {
        for value in values {
            self.value_edge(from, value);
        }
    }

    fn mark_live(&mut self) {
        // Strong references not accounted for by the captured graph are roots.
        let mut pending: Vec<_> = self
            .nodes
            .iter()
            .filter_map(|(&id, node)| (node.strong > node.internal).then_some(id))
            .collect();
        while let Some(id) = pending.pop() {
            if let Some(node) = self.nodes.get_mut(&id) {
                if !node.live {
                    node.live = true;
                    pending.extend(node.edges.iter().copied());
                }
            }
        }
    }
}
