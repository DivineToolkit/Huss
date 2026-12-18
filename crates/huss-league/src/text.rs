//! String ordering close to JS `a.localeCompare(b, undefined, { numeric })` (ICU root collation):
//! punctuation and spaces before digits before letters, letters case-insensitive (lowercase first on a tie),
//! and with `numeric` runs of digits compared by value.

use std::cmp::Ordering;

fn class(c: char) -> u8 {
    if c.is_ascii_digit() {
        1
    } else if c.is_alphabetic() {
        2
    } else {
        0
    }
}

fn primary(a: &str, b: &str, numeric: bool) -> Ordering {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (ca, cb) = (a[i], b[j]);
        if numeric && ca.is_ascii_digit() && cb.is_ascii_digit() {
            let si = i;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let na: String = a[si..i].iter().collect::<String>().trim_start_matches('0').to_string();
            let nb: String = b[sj..j].iter().collect::<String>().trim_start_matches('0').to_string();
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(&nb));
            if o != Ordering::Equal {
                return o;
            }
            continue;
        }
        let o = class(ca).cmp(&class(cb)).then_with(|| {
            let (la, lb) = (ca.to_lowercase().next().unwrap_or(ca), cb.to_lowercase().next().unwrap_or(cb));
            la.cmp(&lb)
        });
        if o != Ordering::Equal {
            return o;
        }
        i += 1;
        j += 1;
    }
    (a.len() - i).cmp(&(b.len() - j))
}

pub fn locale_cmp(a: &str, b: &str, numeric: bool) -> Ordering {
    primary(a, b, numeric).then_with(|| {
        // tertiary: lowercase before uppercase
        for (x, y) in a.chars().zip(b.chars()) {
            if x != y {
                let o = y.is_uppercase().cmp(&x.is_uppercase()).reverse();
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
        a.cmp(b)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order() {
        let mut v = vec!["idle10", "Idle2", "idle1", "attack_1", "Attack", "run", "_x", "9"];
        v.sort_by(|a, b| locale_cmp(a, b, true));
        assert_eq!(v, vec!["_x", "9", "Attack", "attack_1", "idle1", "Idle2", "idle10", "run"]);
        assert_eq!(locale_cmp("a", "A", false), Ordering::Less);
    }
}
