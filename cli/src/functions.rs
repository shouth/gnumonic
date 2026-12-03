// SPDX-License-Identifier: Apache-2.0
//
// The same function in different units: the same in the database's
// dimension of functions (db::ingest) when every unit that uses it compiles
// it alike, as inline functions and template instances are; and the
// template a function is an instance of, by its name.

use crate::invocation::Function;

pub fn group_key(name: &str) -> (String, bool) {
    match template_key(name) {
        Some(key) => (key, true),
        None => (name.to_owned(), false),
    }
}

/// The same function in different units. Those that every user compiles
/// (inline functions, instances) are told by their structure and the file
/// they are defined in (`file`, absolute): the same in every unit that
/// includes it, and apart from one of the same structure in another file,
/// as a struct of the same name in two headers of different programs. Others
/// by where they are defined, too: internal ones, and those of different
/// programs (main).
pub fn identity(f: &Function, file: Option<&str>) -> String {
    let base = match (f.identity, f.asm_name) {
        (Some(identity), _) => format!("#{identity:016x}"),
        (None, Some(asm)) => strip_clone_suffix(asm).to_owned(),
        (None, None) => strip_clone_suffix(f.name).to_owned(),
    };
    // An instance that is instantiated explicitly is not COMDAT there; one
    // that is not emitted is not either.
    if f.comdat || (f.public && (f.everywhere || template_key(f.name).is_some())) {
        match file {
            Some(file) => format!("{base}@{file}"),
            None => base,
        }
    } else {
        format!("{base}@{}:{}", file.unwrap_or("?"), f.line)
    }
}

pub fn strip_clone_suffix(name: &str) -> &str {
    let word = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    let mut name = name;
    while let Some((base, suffix)) = name.rsplit_once('.') {
        if !word(suffix) || base.is_empty() || base.ends_with('.') {
            break;
        }
        name = base;
    }
    name
}

pub fn template_key(name: &str) -> Option<String> {
    let mut key = String::with_capacity(name.len());
    let mut depth = 0usize;
    let mut templated = false;
    let chars: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '<' && depth == 0 && key.ends_with("operator") {
            while i < chars.len() && matches!(chars[i], '<' | '=' | '>') {
                key.push(chars[i]);
                i += 1;
            }
            continue;
        }
        match c {
            '<' => {
                if depth == 0 {
                    key.push_str("<...>");
                    templated = true;
                }
                depth += 1;
            }
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => key.push(c),
            _ => {}
        }
        i += 1;
    }
    templated.then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inline(
        name: &'static str,
        file: &'static str,
        line: i64,
    ) -> (Function<'static>, &'static str) {
        let f = Function {
            name,
            asm_name: None,
            file: Some(file),
            line,
            passes_ns: 0,
            pass_times: &[],
            body: None,
            comdat: true,
            public: true,
            declared_inline: true,
            everywhere: true,
            identity: Some(7),
            code: Default::default(),
            inlined: &[],
        };
        (f, file)
    }

    #[test]
    fn inline_functions_are_one_where_they_are_defined() {
        let id = |(f, file): (Function, &str)| identity(&f, Some(file));
        // The same header in two units: one function.
        assert_eq!(
            id(inline("U::f", "/p/a.h", 3)),
            id(inline("U::f", "/p/a.h", 3))
        );
        // The same structure in two headers (a struct U in each): two.
        assert_ne!(
            id(inline("U::f", "/p/a.h", 3)),
            id(inline("U::f", "/p/b.h", 3))
        );
    }

    #[test]
    fn template_keys() {
        assert_eq!(
            template_key("std::vector<Item<0> >::_M_realloc_insert<const Item<0>&>").as_deref(),
            Some("std::vector<...>::_M_realloc_insert<...>")
        );
        assert_eq!(template_key("main"), None);
        assert_eq!(
            template_key("Item<3>::operator<").as_deref(),
            Some("Item<...>::operator<")
        );
        assert_eq!(
            template_key("std::operator<< <char>").as_deref(),
            Some("std::operator<< <...>")
        );
    }

    #[test]
    fn clone_suffixes() {
        assert_eq!(
            strip_clone_suffix("_ZN3fmt6detail13format_dragonE.isra.0"),
            "_ZN3fmt6detail13format_dragonE"
        );
        assert_eq!(strip_clone_suffix("foo"), "foo");
        assert_eq!(strip_clone_suffix("foo.constprop.0.isra.0"), "foo");
        assert_eq!(strip_clone_suffix("f<Args ...>::g"), "f<Args ...>::g");
        assert_eq!(
            strip_clone_suffix("f<Args ...>::g.part.0"),
            "f<Args ...>::g"
        );
        assert_eq!(strip_clone_suffix("f<1.5e+0>"), "f<1.5e+0>");
    }
}
