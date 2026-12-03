//! Name conventions shared with Laravel: studly, snake and plural forms used for tables, keys and generated types.

/// `blog_post` or `blogPost` to `BlogPost`.
#[must_use]
pub fn studly(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut upper = true;

    for ch in value.chars() {
        if ch == '_' || ch == '-' || ch == ' ' {
            upper = true;
            continue;
        }

        if upper {
            out.extend(ch.to_uppercase());
            upper = false;
        } else {
            out.push(ch);
        }
    }

    out
}

/// `BlogPost` or `blogPost` to `blog_post`.
#[must_use]
pub fn snake(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 4);
    let chars: Vec<char> = value.chars().collect();

    for (index, ch) in chars.iter().enumerate() {
        if ch.is_uppercase() {
            let previous_lower = index > 0 && (chars[index - 1].is_lowercase() || chars[index - 1].is_ascii_digit());
            let next_lower = chars.get(index + 1).is_some_and(|next| next.is_lowercase());
            let previous_upper = index > 0 && chars[index - 1].is_uppercase();

            if index > 0 && (previous_lower || (previous_upper && next_lower)) && !out.ends_with('_') {
                out.push('_');
            }

            out.extend(ch.to_lowercase());
        } else if *ch == '-' || *ch == ' ' {
            out.push('_');
        } else {
            out.push(*ch);
        }
    }

    out
}

/// The English plural of a lowercase word, with the regular rules Laravel's pluralizer applies most often.
#[must_use]
pub fn plural(word: &str) -> String {
    const UNCOUNTABLE: [&str; 8] = [
        "data",
        "equipment",
        "information",
        "media",
        "metadata",
        "news",
        "series",
        "species",
    ];
    const IRREGULAR: [(&str, &str); 8] = [
        ("person", "people"),
        ("man", "men"),
        ("woman", "women"),
        ("child", "children"),
        ("mouse", "mice"),
        ("goose", "geese"),
        ("foot", "feet"),
        ("tooth", "teeth"),
    ];

    if UNCOUNTABLE.contains(&word) {
        return word.to_owned();
    }

    for (single, many) in IRREGULAR {
        if word == single {
            return many.to_owned();
        }

        if let Some(prefix) = word.strip_suffix(&format!("_{single}")) {
            return format!("{prefix}_{many}");
        }
    }

    let consonant_y = word.len() > 1
        && word.ends_with('y')
        && !matches!(word.as_bytes()[word.len() - 2], b'a' | b'e' | b'i' | b'o' | b'u');

    if consonant_y {
        format!("{}ies", &word[..word.len() - 1])
    } else if word.ends_with("s")
        || word.ends_with('x')
        || word.ends_with('z')
        || word.ends_with("ch")
        || word.ends_with("sh")
    {
        format!("{word}es")
    } else {
        format!("{word}s")
    }
}

/// The English singular of a lowercase plural word, undoing [`plural`] for regular words.
#[must_use]
pub fn singular(word: &str) -> String {
    const IRREGULAR: [(&str, &str); 4] = [
        ("people", "person"),
        ("men", "man"),
        ("women", "woman"),
        ("children", "child"),
    ];

    for (many, single) in IRREGULAR {
        if word == many {
            return single.to_owned();
        }
    }

    if let Some(stem) = word.strip_suffix("ies") {
        format!("{stem}y")
    } else if word.ends_with("sses")
        || word.ends_with("xes")
        || word.ends_with("zes")
        || word.ends_with("ches")
        || word.ends_with("shes")
    {
        word[..word.len() - 2].to_owned()
    } else if let Some(stem) = word.strip_suffix('s') {
        if stem.ends_with('s') {
            word.to_owned()
        } else {
            stem.to_owned()
        }
    } else {
        word.to_owned()
    }
}

/// The table Laravel would use for a model class: `BlogPost` to `blog_posts`.
#[must_use]
pub fn table_for(type_name: &str) -> String {
    let snake = snake(type_name);

    match snake.rsplit_once('_') {
        Some((head, last)) => format!("{head}_{}", plural(last)),
        None => plural(&snake),
    }
}

/// An enum value name for a column: `created_at` to `CREATED_AT`.
#[must_use]
pub fn enum_value_name(column: &str) -> String {
    let mut out = snake(column).to_uppercase();
    out.retain(|ch| ch.is_ascii_alphanumeric() || ch == '_');

    if out.starts_with(|ch: char| ch.is_ascii_digit()) {
        out.insert(0, '_');
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_names() {
        assert_eq!(studly("blog_post"), "BlogPost");
        assert_eq!(studly("orderBy"), "OrderBy");
        assert_eq!(snake("BlogPost"), "blog_post");
        assert_eq!(snake("userID"), "user_id");
        assert_eq!(snake("HTMLPage"), "html_page");
        assert_eq!(table_for("User"), "users");
        assert_eq!(table_for("BlogPost"), "blog_posts");
        assert_eq!(table_for("Category"), "categories");
        assert_eq!(table_for("Address"), "addresses");
        assert_eq!(table_for("Person"), "people");
        assert_eq!(singular("categories"), "category");
        assert_eq!(singular("users"), "user");
        assert_eq!(singular("addresses"), "address");
        assert_eq!(enum_value_name("created_at"), "CREATED_AT");
    }
}
