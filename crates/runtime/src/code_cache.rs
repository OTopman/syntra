use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Cryptographic and semantic identity of a compiled code specialisation (Specification 06 Section 7)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpecialisationIdentity {
    pub function_name: String,
    pub strategy_id: String,
    pub sir_digest: String,
    pub target_triple: String,
    pub guard_fingerprint: String,
}

impl SpecialisationIdentity {
    pub fn new(
        function_name: &str,
        strategy_id: &str,
        sir_digest: &str,
        target_triple: &str,
        guard_fingerprint: &str,
    ) -> Self {
        Self {
            function_name: function_name.to_string(),
            strategy_id: strategy_id.to_string(),
            sir_digest: sir_digest.to_string(),
            target_triple: target_triple.to_string(),
            guard_fingerprint: guard_fingerprint.to_string(),
        }
    }
}

/// An entry stored in the bounded code cache
#[derive(Debug, Clone)]
pub struct CodeCacheEntry {
    pub identity: SpecialisationIdentity,
    pub bytecode_or_native_size: usize,
    pub invocation_count: u64,
    pub last_access: Instant,
    pub active_pins: usize, // Reference count of frames currently executing this code (RUN-025)
    pub is_retired: bool,
}

impl CodeCacheEntry {
    pub fn new(identity: SpecialisationIdentity, size_bytes: usize) -> Self {
        Self {
            identity,
            bytecode_or_native_size: size_bytes,
            invocation_count: 0,
            last_access: Instant::now(),
            active_pins: 0,
            is_retired: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeCacheError {
    CapacityExceeded,
    EntryPinned(String),
    NotFound(String),
    AlreadyExists(String),
}

/// Thread-Safe Bounded Code Cache (Specification 06 Section 7)
#[derive(Debug)]
pub struct CodeCache {
    entries: HashMap<SpecialisationIdentity, CodeCacheEntry>,
    max_entries: usize,
    max_memory_bytes: usize,
    current_memory_bytes: usize,
}

impl CodeCache {
    pub fn new(max_entries: usize, max_memory_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            max_entries,
            max_memory_bytes,
            current_memory_bytes: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn current_memory(&self) -> usize {
        self.current_memory_bytes
    }

    pub fn contains_active(&self, id: &SpecialisationIdentity) -> bool {
        self.entries.get(id).is_some_and(|entry| !entry.is_retired)
    }

    /// Lookup a specialization entry and update its access statistics
    pub fn lookup(&mut self, id: &SpecialisationIdentity) -> Option<&CodeCacheEntry> {
        if let Some(entry) = self.entries.get_mut(id) {
            if !entry.is_retired {
                entry.invocation_count = entry.invocation_count.saturating_add(1);
                entry.last_access = Instant::now();
                return Some(entry);
            }
        }
        None
    }

    /// Pin an entry to protect it from eviction while executing (Specification 06, RUN-025)
    pub fn pin(&mut self, id: &SpecialisationIdentity) -> Result<(), CodeCacheError> {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.active_pins = entry
                .active_pins
                .checked_add(1)
                .ok_or(CodeCacheError::CapacityExceeded)?;
            entry.last_access = Instant::now();
            Ok(())
        } else {
            Err(CodeCacheError::NotFound(id.function_name.clone()))
        }
    }

    /// Unpin an entry when execution frame completes
    pub fn unpin(&mut self, id: &SpecialisationIdentity) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.active_pins = entry.active_pins.saturating_sub(1);
        }
    }

    /// Retire an entry so subsequent invocations fall back to baseline
    pub fn retire(&mut self, id: &SpecialisationIdentity) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.is_retired = true;
        }
    }

    pub fn retire_function_strategy(&mut self, function: &str, strategy: &str) {
        for entry in self.entries.values_mut() {
            if entry.identity.function_name == function && entry.identity.strategy_id == strategy {
                entry.is_retired = true;
            }
        }
    }

    pub fn retire_function_digest_strategy(
        &mut self,
        function: &str,
        sir_digest: &str,
        strategy: &str,
    ) {
        for entry in self.entries.values_mut() {
            if entry.identity.function_name == function
                && entry.identity.sir_digest == sir_digest
                && entry.identity.strategy_id == strategy
            {
                entry.is_retired = true;
            }
        }
    }

    /// Inserts a new code specialization, evicting unpinned LRU entries if capacity is reached.
    /// Returns the identities of any evicted entries so callers can purge auxiliary maps.
    pub fn insert(
        &mut self,
        entry: CodeCacheEntry,
    ) -> Result<Vec<SpecialisationIdentity>, CodeCacheError> {
        let size = entry.bytecode_or_native_size;
        if self.max_entries == 0 || size > self.max_memory_bytes {
            return Err(CodeCacheError::CapacityExceeded);
        }

        let existing = self.entries.get(&entry.identity);
        if existing.is_some_and(|current| current.active_pins > 0) {
            return Err(CodeCacheError::EntryPinned(
                entry.identity.function_name.clone(),
            ));
        }
        let replaced_size = existing.map_or(0, |current| current.bytecode_or_native_size);
        let replaced_count = if existing.is_some() { 1 } else { 0 };
        let mut future_len = self
            .entries
            .len()
            .checked_sub(replaced_count)
            .and_then(|len| len.checked_add(1))
            .ok_or(CodeCacheError::CapacityExceeded)?;
        let mut future_bytes = self
            .current_memory_bytes
            .checked_sub(replaced_size)
            .and_then(|bytes| bytes.checked_add(size))
            .ok_or(CodeCacheError::CapacityExceeded)?;
        let mut evictions = Vec::new();

        // Plan evictions first so a failed insertion leaves the old cache contents intact.
        while future_len > self.max_entries || future_bytes > self.max_memory_bytes {
            let candidate = self
                .entries
                .iter()
                .filter(|(id, current)| {
                    let id = *id;
                    id != &entry.identity
                        && current.active_pins == 0
                        && !evictions.iter().any(|evicted| evicted == id)
                })
                .min_by_key(|(_, current)| current.last_access)
                .map(|(id, current)| (id.clone(), current.bytecode_or_native_size));
            let Some((id, removed_size)) = candidate else {
                return Err(CodeCacheError::CapacityExceeded);
            };
            future_len = future_len.saturating_sub(1);
            future_bytes = future_bytes
                .checked_sub(removed_size)
                .ok_or(CodeCacheError::CapacityExceeded)?;
            evictions.push(id);
        }

        for id in &evictions {
            self.entries.remove(id);
        }
        if let Some(old) = self.entries.remove(&entry.identity) {
            debug_assert_eq!(old.active_pins, 0);
        }
        self.current_memory_bytes = future_bytes;
        self.entries.insert(entry.identity.clone(), entry);
        Ok(evictions)
    }
}

pub type SharedCodeCache = Arc<Mutex<CodeCache>>;

pub fn create_shared_code_cache(max_entries: usize, max_bytes: usize) -> SharedCodeCache {
    Arc::new(Mutex::new(CodeCache::new(max_entries, max_bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_code_cache_lru_and_active_pinning() {
        let mut cache = CodeCache::new(2, 1024);

        let id1 = SpecialisationIdentity::new("fn1", "opt1", "d1", "x86_64", "g1");
        let id2 = SpecialisationIdentity::new("fn2", "opt1", "d2", "x86_64", "g2");
        let id3 = SpecialisationIdentity::new("fn3", "opt1", "d3", "x86_64", "g3");

        assert!(cache.insert(CodeCacheEntry::new(id1.clone(), 100)).is_ok());
        assert!(cache.insert(CodeCacheEntry::new(id2.clone(), 100)).is_ok());

        // Pin id1 so it cannot be evicted
        assert!(cache.pin(&id1).is_ok());

        // Inserting id3 must evict unpinned id2, keeping pinned id1
        assert!(cache.insert(CodeCacheEntry::new(id3.clone(), 100)).is_ok());

        assert!(
            cache.lookup(&id1).is_some(),
            "Pinned entry must NOT be evicted"
        );
        assert!(
            cache.lookup(&id2).is_none(),
            "Unpinned LRU entry must be evicted"
        );
        assert!(cache.lookup(&id3).is_some());

        // Unpin id1 and retire it
        cache.unpin(&id1);
        cache.retire(&id1);
        assert!(
            cache.lookup(&id1).is_none(),
            "Retired entry must not be returned by lookup"
        );
    }

    #[test]
    fn rejects_zero_entry_capacity_and_oversized_first_entry() {
        let mut zero_entries = CodeCache::new(0, 1024);
        let id = SpecialisationIdentity::new("fn", "opt", "digest", "target", "guard");
        assert_eq!(
            zero_entries.insert(CodeCacheEntry::new(id.clone(), 0)),
            Err(CodeCacheError::CapacityExceeded)
        );
        assert!(zero_entries.is_empty());

        let mut too_small = CodeCache::new(1, 8);
        assert_eq!(
            too_small.insert(CodeCacheEntry::new(id, 9)),
            Err(CodeCacheError::CapacityExceeded)
        );
        assert!(too_small.is_empty());
        assert_eq!(too_small.current_memory(), 0);
    }

    #[test]
    fn replacement_updates_entry_count_and_memory_accounting() {
        let mut cache = CodeCache::new(1, 100);
        let id = SpecialisationIdentity::new("fn", "opt", "digest", "target", "guard");

        cache
            .insert(CodeCacheEntry::new(id.clone(), 60))
            .expect("initial entry should fit");
        cache
            .insert(CodeCacheEntry::new(id.clone(), 40))
            .expect("smaller replacement should fit");
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.current_memory(), 40);

        cache
            .insert(CodeCacheEntry::new(id.clone(), 100))
            .expect("replacement at the byte limit should fit");
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.current_memory(), 100);

        assert_eq!(
            cache.insert(CodeCacheEntry::new(id.clone(), 101)),
            Err(CodeCacheError::CapacityExceeded)
        );
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.current_memory(), 100);
        assert_eq!(
            cache
                .entries
                .get(&id)
                .map(|entry| entry.bytecode_or_native_size),
            Some(100)
        );
    }

    #[test]
    fn pinned_entry_cannot_be_replaced() {
        let mut cache = CodeCache::new(1, 100);
        let id = SpecialisationIdentity::new("fn", "opt", "digest", "target", "guard");
        cache
            .insert(CodeCacheEntry::new(id.clone(), 60))
            .expect("initial entry should fit");
        cache.pin(&id).expect("entry should pin");

        assert_eq!(
            cache.insert(CodeCacheEntry::new(id.clone(), 40)),
            Err(CodeCacheError::EntryPinned("fn".to_string()))
        );
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.current_memory(), 60);
    }

    #[test]
    fn memory_accounting_overflow_rejects_insertion_without_mutation() {
        let mut cache = CodeCache::new(usize::MAX, usize::MAX);
        let id1 = SpecialisationIdentity::new("fn1", "opt", "d1", "target", "guard");
        let id2 = SpecialisationIdentity::new("fn2", "opt", "d2", "target", "guard");
        cache
            .insert(CodeCacheEntry::new(id1.clone(), usize::MAX))
            .expect("maximum representable entry should fit");

        assert_eq!(
            cache.insert(CodeCacheEntry::new(id2, 1)),
            Err(CodeCacheError::CapacityExceeded)
        );
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.current_memory(), usize::MAX);
        assert!(cache.entries.contains_key(&id1));
    }
}
