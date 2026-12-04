use std::{
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};

use crate::{
    Array, EnumValue, Function, JsonValue, Map, OptionValue, Record, ResultValue, TaskValue, Tuple,
    Value,
};

#[derive(Debug, Default)]
pub(crate) struct GcHeap {
    objects: HashMap<*const (), WeakObject>,
    next_cycle_sweep: usize,
}

impl GcHeap {
    pub(crate) fn alloc_string(&mut self, value: &str) -> Rc<str> {
        let value = Rc::<str>::from(value);
        self.track(WeakObject::String(Rc::downgrade(&value)));
        value
    }

    pub(crate) fn alloc_function(&mut self, function: Function) -> Rc<Function> {
        let function = Rc::new(function);
        self.track(WeakObject::Function(Rc::downgrade(&function)));
        function
    }

    pub(crate) fn live_functions(&self) -> impl Iterator<Item = Rc<Function>> + '_ {
        self.objects.values().filter_map(|object| match object {
            WeakObject::Function(value) => value.upgrade(),
            _ => None,
        })
    }

    pub(crate) fn alloc_array(&mut self, array: Array) -> Rc<Array> {
        let array = Rc::new(array);
        self.track(WeakObject::Array(Rc::downgrade(&array)));
        array
    }

    pub(crate) fn tighten_array_limits(&self, max: usize) {
        for object in self.objects.values() {
            if let WeakObject::Array(array) = object {
                if let Some(array) = array.upgrade() {
                    array.tighten_max_length(max);
                }
            }
        }
    }

    pub(crate) fn alloc_tuple(&mut self, tuple: Tuple) -> Rc<Tuple> {
        let tuple = Rc::new(tuple);
        self.track(WeakObject::Tuple(Rc::downgrade(&tuple)));
        tuple
    }

    pub(crate) fn alloc_map(&mut self, map: Map) -> Rc<Map> {
        let map = Rc::new(map);
        self.track(WeakObject::Map(Rc::downgrade(&map)));
        map
    }

    pub(crate) fn alloc_option(&mut self, option: OptionValue) -> Rc<OptionValue> {
        let option = Rc::new(option);
        self.track(WeakObject::Option(Rc::downgrade(&option)));
        option
    }

    pub(crate) fn alloc_result(&mut self, result: ResultValue) -> Rc<ResultValue> {
        let result = Rc::new(result);
        self.track(WeakObject::Result(Rc::downgrade(&result)));
        result
    }

    pub(crate) fn alloc_enum(&mut self, value: EnumValue) -> Rc<EnumValue> {
        let value = Rc::new(value);
        self.track(WeakObject::Enum(Rc::downgrade(&value)));
        value
    }

    pub(crate) fn alloc_record(&mut self, record: Record) -> Rc<Record> {
        let record = Rc::new(record);
        self.track(WeakObject::Record(Rc::downgrade(&record)));
        record
    }

    #[inline(never)]
    fn track(&mut self, object: WeakObject) {
        self.objects.entry(object.address()).or_insert(object);
    }

    pub(crate) fn track_value(
        &mut self,
        value: &Value,
        array_limit: Option<usize>,
    ) -> Result<(), (usize, usize)> {
        self.collect();
        let mut new_arrays = Vec::new();
        let mut pending = Pending::default();
        pending.push(value);
        while let Some(value) = pending.values.pop() {
            match value {
                Value::String(value) => self.track(WeakObject::String(Rc::downgrade(&value))),
                Value::Json(value) => self.track(WeakObject::Json(Rc::downgrade(&value))),
                Value::Array(array) => {
                    // Already admitted arrays may exceed a cap lowered later.
                    if !self.objects.contains_key(&address(&array)) {
                        if let Some(max) = array_limit {
                            let len = array.len();
                            if len > max {
                                return Err((len, max));
                            }
                        }
                        new_arrays.push(array.clone());
                    }
                    array.with_elements(|elements| pending.extend(elements));
                }
                Value::Tuple(tuple) => {
                    self.track(WeakObject::Tuple(Rc::downgrade(&tuple)));
                    pending.extend(tuple.elements());
                }
                Value::Map(map) => {
                    self.track(WeakObject::Map(Rc::downgrade(&map)));
                    map.with_entries(|entries| pending.extend(entries.values()));
                }
                Value::Option(option) => {
                    self.track(WeakObject::Option(Rc::downgrade(&option)));
                    pending.extend(option.payload());
                }
                Value::Result(result) => {
                    self.track(WeakObject::Result(Rc::downgrade(&result)));
                    pending.push(result.payload());
                }
                Value::Task(task) => {
                    self.track(WeakObject::Task(Rc::downgrade(&task)));
                    pending.extend(task.ready_payload());
                }
                Value::Enum(value) => {
                    self.track(WeakObject::Enum(Rc::downgrade(&value)));
                    pending.extend(value.payload());
                }
                Value::Record(record) => {
                    self.track(WeakObject::Record(Rc::downgrade(&record)));
                    pending.extend(record.fields().values());
                }
                Value::Function(function) => {
                    self.track(WeakObject::Function(Rc::downgrade(&function)))
                }
                Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) => unreachable!(),
            }
        }
        // Admit new arrays only after the entire returned value passes validation.
        for array in new_arrays {
            if let Some(max) = array_limit {
                array.tighten_max_length(max);
            }
            self.track(WeakObject::Array(Rc::downgrade(&array)));
        }
        Ok(())
    }

    pub(crate) fn collect(&mut self) {
        self.objects.retain(|_, object| object.is_live());
    }

    pub(crate) fn cycle_sweep_due(&self) -> bool {
        self.objects.len() >= self.next_cycle_sweep.max(128)
    }

    #[inline(never)]
    pub(crate) fn collect_cycles(&mut self) -> bool {
        self.collect();
        if self.objects.is_empty() {
            self.next_cycle_sweep = 128;
            return false;
        }

        let mut nodes: HashMap<*const (), CycleNode> = HashMap::new();
        let mut kept = Vec::new();
        let mut work = Vec::new();

        for object in self.objects.values() {
            if let Some(keep) = object.upgrade() {
                if let Some((id, strong)) = value_address_and_strong(&keep) {
                    if let std::collections::hash_map::Entry::Vacant(entry) = nodes.entry(id) {
                        entry.insert(CycleNode {
                            strong: strong - 1,
                            internal: 0,
                            edges: Vec::new(),
                            live: false,
                        });
                        kept.push(keep);
                        work.push(kept.len() - 1);
                    }
                }
            }
        }

        while let Some(idx) = work.pop() {
            let parent = kept[idx].clone();
            let Some((parent_id, _)) = value_address_and_strong(&parent) else {
                continue;
            };
            let ok = visit_value_children(&parent, |child| {
                let Some((child_id, strong)) = value_address_and_strong(child) else {
                    return;
                };
                if let std::collections::hash_map::Entry::Vacant(entry) = nodes.entry(child_id) {
                    entry.insert(CycleNode {
                        strong,
                        internal: 0,
                        edges: Vec::new(),
                        live: false,
                    });
                    kept.push(child.clone());
                    work.push(kept.len() - 1);
                }
                nodes.get_mut(&child_id).unwrap().internal += 1;
                nodes.get_mut(&parent_id).unwrap().edges.push(child_id);
            });
            if !ok {
                nodes.get_mut(&parent_id).unwrap().live = true;
            }
        }

        let mut live_queue = Vec::new();
        for (&id, node) in &mut nodes {
            if node.live || node.strong > node.internal {
                node.live = true;
                live_queue.push(id);
            }
        }

        while let Some(id) = live_queue.pop() {
            let edges = nodes[&id].edges.clone();
            for next in edges {
                if let Some(neighbor) = nodes.get_mut(&next) {
                    if !neighbor.live {
                        neighbor.live = true;
                        live_queue.push(next);
                    }
                }
            }
        }

        let mut has_dead = false;
        let mut cleared_arrays = Vec::new();
        let mut cleared_maps = Vec::new();
        for keep in &kept {
            let Some((id, _)) = value_address_and_strong(keep) else {
                continue;
            };
            if !nodes[&id].live {
                has_dead = true;
                match keep {
                    Value::Array(array) => {
                        if let Some(elements) = array.take_elements_for_gc() {
                            cleared_arrays.push(elements);
                        }
                    }
                    Value::Map(map) => {
                        if let Some(entries) = map.take_entries_for_gc() {
                            cleared_maps.push(entries);
                        }
                    }
                    _ => {}
                }
            }
        }

        drop(kept);
        drop(cleared_arrays);
        drop(cleared_maps);

        let before = self.objects.len();
        self.collect();
        self.next_cycle_sweep = self.objects.len().saturating_mul(2).max(128);
        has_dead && self.objects.len() != before
    }

    pub(crate) fn object_count(&self) -> usize {
        self.objects
            .values()
            .filter(|object| object.is_live())
            .count()
    }
}

impl Drop for GcHeap {
    fn drop(&mut self) {
        self.collect_cycles();
    }
}

fn address<T: ?Sized>(value: &Rc<T>) -> *const () {
    Rc::as_ptr(value).cast()
}

#[derive(Debug)]
enum WeakObject {
    String(Weak<str>),
    Json(Weak<JsonValue>),
    Array(Weak<Array>),
    Tuple(Weak<Tuple>),
    Map(Weak<Map>),
    Option(Weak<OptionValue>),
    Result(Weak<ResultValue>),
    Enum(Weak<EnumValue>),
    Record(Weak<Record>),
    Function(Weak<Function>),
    Task(Weak<TaskValue>),
}

impl WeakObject {
    fn address(&self) -> *const () {
        match self {
            Self::String(value) => value.as_ptr().cast(),
            Self::Json(value) => value.as_ptr().cast(),
            Self::Array(value) => value.as_ptr().cast(),
            Self::Tuple(value) => value.as_ptr().cast(),
            Self::Map(value) => value.as_ptr().cast(),
            Self::Option(value) => value.as_ptr().cast(),
            Self::Result(value) => value.as_ptr().cast(),
            Self::Enum(value) => value.as_ptr().cast(),
            Self::Record(value) => value.as_ptr().cast(),
            Self::Function(value) => value.as_ptr().cast(),
            Self::Task(value) => value.as_ptr().cast(),
        }
    }

    fn is_live(&self) -> bool {
        match self {
            Self::String(value) => value.strong_count() > 0,
            Self::Json(value) => value.strong_count() > 0,
            Self::Array(value) => value.strong_count() > 0,
            Self::Tuple(value) => value.strong_count() > 0,
            Self::Map(value) => value.strong_count() > 0,
            Self::Option(value) => value.strong_count() > 0,
            Self::Result(value) => value.strong_count() > 0,
            Self::Enum(value) => value.strong_count() > 0,
            Self::Record(value) => value.strong_count() > 0,
            Self::Function(value) => value.strong_count() > 0,
            Self::Task(value) => value.strong_count() > 0,
        }
    }

    fn upgrade(&self) -> Option<Value> {
        match self {
            Self::String(value) => value.upgrade().map(Value::String),
            Self::Json(value) => value.upgrade().map(Value::Json),
            Self::Array(value) => value.upgrade().map(Value::Array),
            Self::Tuple(value) => value.upgrade().map(Value::Tuple),
            Self::Map(value) => value.upgrade().map(Value::Map),
            Self::Option(value) => value.upgrade().map(Value::Option),
            Self::Result(value) => value.upgrade().map(Value::Result),
            Self::Enum(value) => value.upgrade().map(Value::Enum),
            Self::Record(value) => value.upgrade().map(Value::Record),
            Self::Function(value) => value.upgrade().map(Value::Function),
            Self::Task(value) => value.upgrade().map(Value::Task),
        }
    }
}

struct CycleNode {
    strong: usize,
    internal: usize,
    edges: Vec<*const ()>,
    live: bool,
}

fn visit_value_children(value: &Value, mut visit: impl FnMut(&Value)) -> bool {
    match value {
        Value::String(_)
        | Value::Json(_)
        | Value::Function(_)
        | Value::Null
        | Value::Bool(_)
        | Value::Int(_)
        | Value::Float(_) => true,
        Value::Array(v) => v
            .with_elements_try(|elements| {
                for value in elements {
                    visit(value);
                }
            })
            .is_some(),
        Value::Tuple(v) => {
            for value in v.elements() {
                visit(value);
            }
            true
        }
        Value::Map(v) => v
            .with_entries_try(|entries| {
                for value in entries.values() {
                    visit(value);
                }
            })
            .is_some(),
        Value::Option(v) => {
            if let Some(payload) = v.payload() {
                visit(payload);
            }
            true
        }
        Value::Result(v) => {
            visit(v.payload());
            true
        }
        Value::Enum(v) => {
            if let Some(payload) = v.payload() {
                visit(payload);
            }
            true
        }
        Value::Record(v) => {
            for value in v.fields().values() {
                visit(value);
            }
            true
        }
        Value::Task(v) => {
            if let Some(payload) = v.ready_payload() {
                visit(payload);
            }
            true
        }
    }
}

fn value_address_and_strong(value: &Value) -> Option<(*const (), usize)> {
    match value {
        Value::String(v) => Some((address(v), Rc::strong_count(v))),
        Value::Json(v) => Some((address(v), Rc::strong_count(v))),
        Value::Array(v) => Some((address(v), Rc::strong_count(v))),
        Value::Tuple(v) => Some((address(v), Rc::strong_count(v))),
        Value::Map(v) => Some((address(v), Rc::strong_count(v))),
        Value::Option(v) => Some((address(v), Rc::strong_count(v))),
        Value::Result(v) => Some((address(v), Rc::strong_count(v))),
        Value::Enum(v) => Some((address(v), Rc::strong_count(v))),
        Value::Record(v) => Some((address(v), Rc::strong_count(v))),
        Value::Function(v) => Some((address(v), Rc::strong_count(v))),
        Value::Task(v) => Some((address(v), Rc::strong_count(v))),
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) => None,
    }
}

#[derive(Default)]
struct Pending {
    seen: HashSet<*const ()>,
    values: Vec<Value>,
}

impl Pending {
    fn push(&mut self, value: &Value) {
        let id = match value {
            Value::String(value) => address(value),
            Value::Json(value) => address(value),
            Value::Array(value) => address(value),
            Value::Tuple(value) => address(value),
            Value::Map(value) => address(value),
            Value::Option(value) => address(value),
            Value::Result(value) => address(value),
            Value::Task(value) => address(value),
            Value::Enum(value) => address(value),
            Value::Record(value) => address(value),
            Value::Function(value) => address(value),
            Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) => return,
        };
        if self.seen.insert(id) {
            self.values.push(value.clone());
        }
    }

    fn extend<'a>(&mut self, values: impl IntoIterator<Item = &'a Value>) {
        for value in values {
            self.push(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Type;

    #[test]
    fn tracks_cyclic_records_once() {
        let children = Rc::new(Map::new(Type::Record("Node".into()), Default::default()));
        let root = Value::Record(Rc::new(Record::new(
            "Node".into(),
            [("children".into(), Value::Map(children.clone()))].into(),
        )));
        children.set("parent".into(), root.clone());

        let mut heap = GcHeap::default();
        let tracked = heap.track_value(&root, None);
        assert!(children.delete("parent"));
        tracked.unwrap();
        assert_eq!(heap.object_count(), 2);

        drop(root);
        drop(children);
        heap.collect();
        assert_eq!(heap.object_count(), 0);
    }

    #[test]
    fn visited_objects_are_not_rescheduled_after_processing() {
        let value = Value::array(Type::Int, vec![Value::Int(1)]);
        let mut pending = Pending::default();
        pending.push(&value);
        assert_eq!(pending.values.pop(), Some(value.clone()));
        pending.push(&value);
        assert!(pending.values.is_empty());
    }

    #[test]
    fn shared_children_count_as_one_heap_object_each() {
        let item = Value::string("shared");
        let inner = Value::array(Type::Str, vec![item.clone(), item]);
        let root = Value::array(Type::Array(Box::new(Type::Str)), vec![inner.clone(), inner]);
        let mut heap = GcHeap::default();
        heap.track_value(&root, Some(2)).unwrap();
        heap.track_value(&root, Some(2)).unwrap();
        assert_eq!(heap.object_count(), 3);
        drop(root);
        heap.collect();
        assert_eq!(heap.object_count(), 0);
    }

    #[test]
    fn collects_unreachable_cyclic_containers_without_dropping_live_cycles() {
        let dead_links = Rc::new(Map::new(Type::Record("Node".into()), Default::default()));
        let dead_root = Value::Record(Rc::new(Record::new(
            "Node".into(),
            [("links".into(), Value::Map(dead_links.clone()))].into(),
        )));
        dead_links.set("self".into(), dead_root.clone());

        let live_links = Rc::new(Map::new(Type::Record("Node".into()), Default::default()));
        let live_root = Value::Record(Rc::new(Record::new(
            "Node".into(),
            [("links".into(), Value::Map(live_links.clone()))].into(),
        )));
        live_links.set("self".into(), live_root.clone());

        let mut heap = GcHeap::default();
        heap.track_value(&dead_root, None).unwrap();
        heap.track_value(&live_root, None).unwrap();
        assert_eq!(heap.object_count(), 4);

        drop(dead_root);
        drop(dead_links);
        drop(live_links);

        assert!(heap.collect_cycles());
        assert_eq!(heap.object_count(), 2);

        drop(live_root);
        assert!(heap.collect_cycles());
        assert_eq!(heap.object_count(), 0);
    }
}
