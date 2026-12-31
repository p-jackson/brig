const LONGEST_BRANCH_NAME: usize = 200;
const LOCK: &str = ".lock";
const SPECIAL: [char; 8] = [' ', '~', '^', ':', '?', '*', '[', '\\'];

fn is_part(part: &str) -> bool {
    !part.is_empty() && !part.starts_with('.') && !part.ends_with(LOCK)
}

pub fn is_branch(name: &str) -> bool {
    name.len() <= LONGEST_BRANCH_NAME
        && !["@", "HEAD"].contains(&name)
        && !name.starts_with('-')
        && !name.starts_with("refs/heads/")
        && !name.ends_with('.')
        && !["..", "@{"].iter().any(|pair| name.contains(pair))
        && !name
            .chars()
            .any(|each| each.is_control() || SPECIAL.contains(&each))
        && name.split('/').all(is_part)
}
