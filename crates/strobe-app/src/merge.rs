// ============================================================================
// Module:       strobe_app::merge
// Description:  Merges a settings file two running Strobes both changed, key
//               by key, so the one that saves last does not take back what
//               the other one saved.
//
// Dependencies: toml, serde_json
// ============================================================================

//! Three-way merge of a settings file (D1265).
//!
//! Each running Strobe keeps the settings in memory and writes the file
//! whole. With two running, the one that saved last used to write its own
//! idea of every setting, which took back what the other had just saved.
//! [`merged`] compares three trees instead: what this Strobe last had
//! (`base`), what it has now (`ours`) and what the file holds (`theirs`).
//!
//! - A key this Strobe did not change keeps the file's value, a removal
//!   included.
//! - A key it did change takes its value.
//! - Tables are compared key by key, at any depth.
//! - A list of texts (favourites, scene folders, recent playlists) that both
//!   changed keeps what each added and loses what each removed. Any other
//!   list goes whole, this Strobe's version if it changed it, since its
//!   entries have numbers that would collide.

/// A tree of settings: a TOML or a JSON value.
pub trait Tree: Clone + PartialEq {
    /// The keys, when it is a table.
    fn keys(&self) -> Option<Vec<String>>;
    /// The value under `key`, when it is a table that has it.
    fn at(&self, key: &str) -> Option<&Self>;
    /// Puts `value` under `key`, or takes the key away.
    fn put(&mut self, key: &str, value: Option<Self>);
    /// The texts, when it is a list of nothing else.
    fn texts(&self) -> Option<Vec<String>>;
    /// A list of texts.
    fn of_texts(texts: Vec<String>) -> Self;
}

impl Tree for toml::Value {
    fn keys(&self) -> Option<Vec<String>> {
        self.as_table().map(|table| table.keys().cloned().collect())
    }

    fn at(&self, key: &str) -> Option<&Self> {
        self.as_table().and_then(|table| table.get(key))
    }

    fn put(&mut self, key: &str, value: Option<Self>) {
        if let Some(table) = self.as_table_mut() {
            match value {
                Some(value) => {
                    table.insert(key.to_string(), value);
                }
                None => {
                    table.remove(key);
                }
            }
        }
    }

    fn texts(&self) -> Option<Vec<String>> {
        self.as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect()
    }

    fn of_texts(texts: Vec<String>) -> Self {
        Self::Array(texts.into_iter().map(Self::String).collect())
    }
}

impl Tree for serde_json::Value {
    fn keys(&self) -> Option<Vec<String>> {
        self.as_object().map(|map| map.keys().cloned().collect())
    }

    fn at(&self, key: &str) -> Option<&Self> {
        self.as_object().and_then(|map| map.get(key))
    }

    fn put(&mut self, key: &str, value: Option<Self>) {
        if let Some(map) = self.as_object_mut() {
            match value {
                Some(value) => {
                    map.insert(key.to_string(), value);
                }
                None => {
                    map.remove(key);
                }
            }
        }
    }

    fn texts(&self) -> Option<Vec<String>> {
        self.as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect()
    }

    fn of_texts(texts: Vec<String>) -> Self {
        Self::Array(texts.into_iter().map(Self::String).collect())
    }
}

/// `ours`, with what `theirs` changed since `base` and `ours` did not.
pub fn merged<T: Tree>(base: &T, ours: &T, theirs: &T) -> T {
    value(Some(base), Some(ours), Some(theirs)).unwrap_or_else(|| ours.clone())
}

/// One value of [`merged`]; `None` is a key that is not there.
fn value<T: Tree>(base: Option<&T>, ours: Option<&T>, theirs: Option<&T>) -> Option<T> {
    if ours == base {
        return theirs.cloned();
    }
    if theirs == base || ours == theirs {
        return ours.cloned();
    }
    let (Some(ours), Some(theirs)) = (ours, theirs) else {
        // One removed it and the other changed it: this Strobe's act wins.
        return ours.cloned();
    };
    if let (Some(mut keys), Some(more)) = (ours.keys(), theirs.keys()) {
        keys.extend(more.into_iter().filter(|key| ours.at(key).is_none()));
        let mut table = ours.clone();
        for key in keys {
            let merged = value(
                base.and_then(|base| base.at(&key)),
                ours.at(&key),
                theirs.at(&key),
            );
            table.put(&key, merged);
        }
        return Some(table);
    }
    if let (Some(ours), Some(theirs)) = (ours.texts(), theirs.texts()) {
        let base = base.and_then(T::texts).unwrap_or_default();
        let mut list: Vec<String> = ours
            .iter()
            .filter(|text| theirs.contains(text) || !base.contains(text))
            .cloned()
            .collect();
        for text in theirs {
            if !base.contains(&text) && !list.contains(&text) {
                list.push(text);
            }
        }
        return Some(T::of_texts(list));
    }
    Some(ours.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn tree(text: &str) -> Result<toml::Value> {
        Ok(toml::Value::Table(toml::from_str(text)?))
    }

    #[test]
    fn each_side_keeps_what_it_changed() -> Result<()> {
        let base = tree("theme = \"a\"\nsize = 100\n[fades]\nmanual = \"cut\"\nlength = 1.0\n")?;
        let ours = tree("theme = \"b\"\nsize = 100\n[fades]\nmanual = \"cut\"\nlength = 2.0\n")?;
        let theirs = tree("theme = \"a\"\nsize = 120\n[fades]\nmanual = \"x\"\nlength = 1.0\n")?;
        let expected = tree("theme = \"b\"\nsize = 120\n[fades]\nmanual = \"x\"\nlength = 2.0\n")?;
        assert_eq!(merged(&base, &ours, &theirs), expected, "key by key");
        Ok(())
    }

    #[test]
    fn this_side_wins_a_key_both_changed() -> Result<()> {
        let merged = merged(
            &tree("theme = \"a\"\n")?,
            &tree("theme = \"b\"\n")?,
            &tree("theme = \"c\"\n")?,
        );
        assert_eq!(merged, tree("theme = \"b\"\n")?, "the last to save");
        Ok(())
    }

    #[test]
    fn a_removed_key_stays_removed_and_an_added_one_is_kept() -> Result<()> {
        let base = tree("[layouts.one]\nx = 1\n[layouts.two]\nx = 1\n")?;
        let ours = tree("[layouts.two]\nx = 1\n")?;
        let theirs = tree("[layouts.one]\nx = 1\n[layouts.two]\nx = 1\n[layouts.three]\nx = 1\n")?;
        assert_eq!(
            merged(&base, &ours, &theirs),
            tree("[layouts.two]\nx = 1\n[layouts.three]\nx = 1\n")?,
            "one deleted here, three made there"
        );
        Ok(())
    }

    #[test]
    fn a_list_of_texts_takes_both_sides_changes() -> Result<()> {
        let merged = merged(
            &tree("stars = [\"a\", \"b\", \"c\"]\n")?,
            &tree("stars = [\"b\", \"c\", \"d\"]\n")?,
            &tree("stars = [\"a\", \"b\", \"e\"]\n")?,
        );
        assert_eq!(
            merged,
            tree("stars = [\"b\", \"d\", \"e\"]\n")?,
            "a and c removed, d and e added"
        );
        Ok(())
    }

    #[test]
    fn json_merges_the_same_way() -> Result<()> {
        let merged = merged(
            &serde_json::json!({"osc": {"port": 1, "enabled": false}, "favs": [null, 1]}),
            &serde_json::json!({"osc": {"port": 2, "enabled": false}, "favs": [null, 1]}),
            &serde_json::json!({"osc": {"port": 1, "enabled": true}, "favs": [2, 1]}),
        );
        assert_eq!(
            merged,
            serde_json::json!({"osc": {"port": 2, "enabled": true}, "favs": [2, 1]}),
            "one file's port, the other's switch and fav"
        );
        Ok(())
    }
}
