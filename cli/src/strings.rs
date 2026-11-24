// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

/// String table index; -1 for none.
pub type Sid = i64;

/// Numbers strings in the order they come.
#[derive(Default)]
pub struct Strings {
    pub table: Vec<String>,
    index: HashMap<String, u32>,
}

impl Strings {
    pub fn number(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.index.get(s) {
            return id;
        }
        let id = self.table.len() as u32;
        self.table.push(s.to_owned());
        self.index.insert(s.to_owned(), id);
        id
    }

    pub fn id(&mut self, s: &str) -> Sid {
        self.number(s).into()
    }

    pub fn opt(&mut self, s: Option<&str>) -> Sid {
        s.map_or(-1, |s| self.id(s))
    }
}
