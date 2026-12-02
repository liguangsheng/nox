use std::{
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};

use crate::{
    Array, EnumValue, Function, JsonValue, Map, OptionValue, Record, ResultValue, Tuple, Value,
};

#[derive(Debug, Default)]
pub(crate) struct GcHeap {
    objects: HashMap<*const (), WeakObject>,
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
                Value::Task(task) => pending.extend(task.ready_payload()),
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

    pub(crate) fn object_count(&self) -> usize {
        self.objects
            .values()
            .filter(|object| object.is_live())
            .count()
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
        }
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
}
