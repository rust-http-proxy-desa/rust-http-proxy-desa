//! Groups what the lists show by destination: the server an address points
//! to. It is plain data, with no window, so it can be tested on its own.

use std::collections::HashMap;

/// Splits an address into its destination (`scheme://host:port`) and its
/// route (path and query). An address with no path is the root route, `/`.
/// What is not an address at all is its own destination.
pub fn split_address(url: &str) -> (&str, &str) {
    // Skip the scheme, so its `//` is not taken for the start of the path.
    let authority = url.find("://").map_or(0, |at| at + 3);
    let end = url[authority..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |at| authority + at);
    let (destination, route) = url.split_at(end);
    (destination, if route.is_empty() { "/" } else { route })
}

/// The items of one destination, in the order they came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group<'a, T> {
    pub destination: &'a str,
    /// Each item with its route.
    pub items: Vec<(&'a str, T)>,
}

/// Groups `(address, item)` pairs by destination. The groups come in the
/// order each destination first appeared, so the tree does not shuffle while
/// new items arrive.
pub fn group_by_destination<'a, T>(
    items: impl IntoIterator<Item = (&'a str, T)>,
) -> Vec<Group<'a, T>> {
    let mut groups: Vec<Group<'a, T>> = Vec::new();
    let mut index: HashMap<&'a str, usize> = HashMap::new();
    for (url, item) in items {
        let (destination, route) = split_address(url);
        let at = *index.entry(destination).or_insert_with(|| {
            groups.push(Group {
                destination,
                items: Vec::new(),
            });
            groups.len() - 1
        });
        groups[at].items.push((route, item));
    }
    groups
}

/// The header of a group: where it goes and how many items it holds. A
/// request the proxy answered by itself has no destination.
pub fn group_title(destination: &str, count: usize) -> String {
    if destination.is_empty() {
        format!("sin destino ({count})")
    } else {
        format!("{destination} ({count})")
    }
}
