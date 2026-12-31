const LONGEST_URL: usize = 300;
const LONGEST_OWNER: usize = 39;
const LONGEST_NAME: usize = 100;

fn is_name(name: &str, longest: usize, special: &[char]) -> bool {
    (1..=longest).contains(&name.len())
        && name
            .chars()
            .all(|each| each.is_ascii_alphanumeric() || special.contains(&each))
}

pub fn is_url(url: &str) -> bool {
    let parts: Vec<_> = url.split('/').collect();
    let ["https:", "", "github.com", owner, name, "pull", number] = parts[..] else {
        return false;
    };
    url.len() <= LONGEST_URL
        && is_name(owner, LONGEST_OWNER, &['-', '_'])
        && !owner.starts_with(['-', '_'])
        && is_name(name, LONGEST_NAME, &['-', '_', '.'])
        && ![".", ".."].contains(&name)
        && number
            .parse::<u32>()
            .is_ok_and(|parsed| parsed > 0 && parsed.to_string() == number)
}
