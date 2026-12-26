// Finding an element again after the page changed. The recorded selector is
// tried first. When it is gone, or now points at something else, every
// element of the same sort is scored against what was recorded, and the best
// one is proposed. Only the user's yes makes it the new target.
use serde::{Deserialize, Serialize};

use super::model::Target;

/// Below this nothing is proposed.
const ENOUGH: f64 = 0.62;
/// The best must beat the next by this much, or it is a guess.
const CLEAR: f64 = 0.08;

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub enum Verdict {
    /// It is where it was. The selector to act on.
    Fits(String),
    /// Something else looks like it: ask the user.
    Moved { to: Target, score: u32 },
    /// Nothing is close enough, or two are equally close.
    Lost,
}

fn pairs(text: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    chars.windows(2).map(|w| (w[0], w[1])).collect()
}

/// How alike two texts are, 0 to 1 (Dice, on letter pairs).
fn alike(a: &str, b: &str) -> f64 {
    let (a, b) = (a.trim().to_lowercase(), b.trim().to_lowercase());
    if a == b {
        return 1.0;
    }
    let (pa, mut pb) = (pairs(&a), pairs(&b));
    if pa.is_empty() || pb.is_empty() {
        return 0.0;
    }
    let total = pa.len() + pb.len();
    let mut same = 0;
    for p in &pa {
        if let Some(at) = pb.iter().position(|q| q == p) {
            pb.swap_remove(at);
            same += 1;
        }
    }
    2.0 * same as f64 / total as f64
}

/// The path of a link, without its host, query and numbers.
fn path(href: &str) -> String {
    let rest = href.split_once("://").map_or(href, |(_, r)| r.split_once('/').map_or("", |(_, p)| p));
    rest.split(['?', '#']).next().unwrap_or("").chars().filter(|c| !c.is_ascii_digit()).collect()
}

/// How well `found` matches what was recorded, over the traits it had.
pub fn score(was: &Target, found: &Target) -> f64 {
    let mut parts: Vec<(f64, f64)> = Vec::new();
    let mut add = |weight: f64, had: &str, value: f64| {
        if !had.trim().is_empty() {
            parts.push((weight, value));
        }
    };
    let same = |a: &str, b: &str| if a.eq_ignore_ascii_case(b) { 1.0 } else { 0.0 };
    add(5.0, &was.text, alike(&was.text, &found.text));
    add(2.5, &was.test_id, same(&was.test_id, &found.test_id));
    add(2.0, &was.name, same(&was.name, &found.name));
    add(1.0, &was.tag, same(&was.tag, &found.tag));
    add(1.0, &was.role, same(&was.role, &found.role));
    add(1.5, &was.href, alike(&path(&was.href), &path(&found.href)));
    add(1.5, &was.near, alike(&was.near, &found.near));
    let weight: f64 = parts.iter().map(|(w, _)| w).sum();
    if weight == 0.0 { 0.0 } else { parts.iter().map(|(w, v)| w * v).sum::<f64>() / weight }
}

/// Whether what the selector finds now is still the recorded element. Its
/// words may move a little (“Merge (3)”), but not become another button's.
fn still(was: &Target, now: &Target) -> bool {
    if !was.tag.is_empty() && !was.tag.eq_ignore_ascii_case(&now.tag) {
        return false;
    }
    was.text.trim().is_empty() || alike(&was.text, &now.text) >= 0.6 || {
        let (a, b) = (was.text.trim().to_lowercase(), now.text.trim().to_lowercase());
        !b.is_empty() && a.len() >= 4 && b.contains(&a)
    }
}

/// `at`: what the recorded selector finds now. `others`: what else is there.
pub fn judge(was: &Target, at: Option<&Target>, others: &[Target]) -> Verdict {
    if let Some(now) = at {
        if still(was, now) {
            return Verdict::Fits(now.selector.clone());
        }
    }
    // Written by hand with words only: the one element that says exactly that.
    if was.selector.is_empty() {
        let near = was.near.to_lowercase();
        let fits = |o: &&Target| o.text.trim().eq_ignore_ascii_case(was.text.trim()) && o.near.to_lowercase().contains(&near);
        if let [one] = others.iter().filter(fits).collect::<Vec<_>>().as_slice() {
            return Verdict::Fits(one.selector.clone());
        }
    }
    let mut ranked: Vec<(f64, &Target)> = others.iter().map(|o| (score(was, o), o)).collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    match ranked.as_slice() {
        [(best, to), rest @ ..] if *best >= ENOUGH && rest.first().is_none_or(|(next, _)| best - next >= CLEAR) => {
            Verdict::Moved { to: (*to).clone(), score: (best * 100.0).round() as u32 }
        }
        _ => Verdict::Lost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(selector: &str, tag: &str, text: &str, near: &str) -> Target {
        Target { selector: selector.into(), tag: tag.into(), text: text.into(), near: near.into(), ..Target::default() }
    }

    #[test]
    fn an_unchanged_page_needs_nothing() {
        let was = el("#merge", "button", "Merge pull request", "");
        assert_eq!(judge(&was, Some(&el("#merge", "button", "Merge pull request", "")), &[]), Verdict::Fits("#merge".into()));
        assert_eq!(judge(&was, Some(&el("#merge", "button", "Merge pull request (2)", "")), &[]), Verdict::Fits("#merge".into()));
    }

    #[test]
    fn a_renamed_id_is_proposed_not_taken() {
        let was = el("#merge", "button", "Merge pull request", "Checks passed");
        let others = [el("#close", "button", "Close pull request", "Checks passed"), el("button.primary", "button", "Merge pull request", "Checks passed"), el("a.x", "a", "Files", "")];
        assert!(matches!(judge(&was, None, &others), Verdict::Moved { to, score } if to.selector == "button.primary" && score > 90));
    }

    #[test]
    fn a_selector_that_now_hits_another_button_is_not_trusted() {
        // The list grew by one: nth-of-type(2) is now "Delete".
        let was = el("li > button:nth-of-type(2)", "button", "Archive", "Invoice 12");
        let now = el("li > button:nth-of-type(2)", "button", "Delete", "Invoice 12");
        let others = [now.clone(), el("li > button:nth-of-type(3)", "button", "Archive", "Invoice 12")];
        assert!(matches!(judge(&was, Some(&now), &others), Verdict::Moved { to, .. } if to.text == "Archive"));
    }

    #[test]
    fn two_equal_matches_are_a_guess_and_refused() {
        let was = el("#a", "button", "Open", "");
        assert_eq!(judge(&was, None, &[el("#b", "button", "Open", ""), el("#c", "button", "Open", "")]), Verdict::Lost);
        assert_eq!(judge(&was, None, &[el("#b", "button", "Sign out", "")]), Verdict::Lost);
        assert_eq!(judge(&was, None, &[]), Verdict::Lost);
    }

    #[test]
    fn words_alone_find_the_one_that_says_them() {
        let was = Target { text: "Assignments".into(), ..Target::default() };
        assert_eq!(judge(&was, None, &[el("#x", "a", "Assignments", ""), el("#y", "a", "Assignments due", "")]), Verdict::Fits("#x".into()));
        let near = Target { text: "Open".into(), near: "Week 6".into(), ..Target::default() };
        assert_eq!(judge(&near, None, &[el("#5", "a", "Open", "Week 5"), el("#6", "a", "Open", "Week 6 brief")]), Verdict::Fits("#6".into()));
    }
}
