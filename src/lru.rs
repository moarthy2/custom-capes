use std::collections::{HashMap, VecDeque};

pub struct Lru {
    capacity: usize,
    map: HashMap<String, Vec<u8>>,
    order: VecDeque<String>,
}

impl Lru {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    #[cfg(test)]
    pub fn get(&mut self, key: &str) -> Option<&Vec<u8>> {
        if let Some(position) = self.order.iter().position(|entry| entry == key)
            && let Some(entry) = self.order.remove(position)
        {
            self.order.push_back(entry);
        }
        self.map.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Vec<u8>)> {
        self.map.iter().map(|(key, value)| (key.as_str(), value))
    }

    pub fn insert(&mut self, key: String, value: Vec<u8>) {
        if self.map.contains_key(&key) {
            if let Some(position) = self.order.iter().position(|entry| entry == &key) {
                self.order.remove(position);
            }
        } else if self.map.len() >= self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::Lru;

    #[test]
    fn evicts_least_recently_used() {
        let mut lru = Lru::new(2);
        lru.insert("a".into(), vec![1]);
        lru.insert("b".into(), vec![2]);
        assert_eq!(lru.get("a"), Some(&vec![1]));
        lru.insert("c".into(), vec![3]);
        assert!(!lru.contains("b"));
        assert!(lru.contains("a"));
        assert!(lru.contains("c"));
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn replacing_keeps_order() {
        let mut lru = Lru::new(2);
        lru.insert("a".into(), vec![1]);
        lru.insert("b".into(), vec![2]);
        lru.insert("a".into(), vec![3]);
        lru.insert("c".into(), vec![4]);
        assert!(!lru.contains("b"));
        assert_eq!(lru.get("a"), Some(&vec![3]));
    }
}
