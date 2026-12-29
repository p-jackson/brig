const LONGEST_TEAM: usize = 16;
const LONGEST_OWNER: usize = 39;
const LONGEST_REPOSITORY: usize = 100;

pub fn is_ticket(text: &str) -> bool {
    is_linear_ticket(text) || is_github_ticket(text)
}

fn is_linear_ticket(text: &str) -> bool {
    text.split_once('-').is_some_and(|(team, number)| {
        team.len() <= LONGEST_TEAM
            && team.starts_with(|first: char| first.is_ascii_uppercase())
            && team
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
            && is_number(number)
    })
}

fn is_github_ticket(text: &str) -> bool {
    let Some((repository, number)) = text.split_once('#') else {
        return false;
    };
    repository.split_once('/').is_some_and(|(owner, name)| {
        owner.len() <= LONGEST_OWNER
            && owner.starts_with(|first: char| first.is_ascii_alphanumeric())
            && owner
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            && (1..=LONGEST_REPOSITORY).contains(&name.len())
            && !matches!(name, "." | "..")
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            && is_number(number)
    })
}

fn is_number(text: &str) -> bool {
    text.starts_with(|first: char| matches!(first, '1'..='9')) && text.parse::<u32>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_is_in_linear_or_on_github() {
        for text in [
            "ENG-123",
            "E-1",
            "W3C-4294967295",
            "owner/repo#12",
            "p-jackson/brig#1",
            "someone_work/.github#7",
            "0a/my_repo.js#30",
        ] {
            assert!(is_ticket(text), "{text}");
        }
    }

    #[test]
    fn anything_else_is_not_a_ticket() {
        let long_team = format!("{}-1", "E".repeat(17));
        let long_owner = format!("{}/repo#1", "a".repeat(40));
        let long_repository = format!("owner/{}#1", "a".repeat(101));
        for text in [
            "",
            "#12",
            "12",
            "ENG",
            "ENG-",
            "-123",
            "eng-123",
            "3NG-123",
            "ENG-0",
            "ENG-012",
            "ENG-+1",
            "ENG-1-2",
            "ENG-4294967296",
            "ENG-12\n",
            " ENG-12",
            "ÉNG-12",
            "repo#12",
            "/repo#12",
            "owner/#12",
            "owner/repo",
            "owner/repo#",
            "owner/repo#0",
            "owner/repo#x",
            "owner/repo#1#2",
            "owner/repo/more#12",
            "owner/..#12",
            "owner/re po#12",
            "-owner/repo#12",
            "own.er/repo#12",
            "https://github.com/owner/repo/issues/12",
            "https://linear.app/team/issue/ENG-123",
            &long_team,
            &long_owner,
            &long_repository,
        ] {
            assert!(!is_ticket(text), "{text:?}");
        }
    }
}
