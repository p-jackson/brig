use crate::Malformed;

pub fn plain_text(field: &'static str, text: String, most: u32) -> Result<String, Malformed> {
    check_length(field, &text, most)?;
    if text.contains(|character: char| character.is_control() && !matches!(character, '\n' | '\t'))
    {
        return Err(Malformed::ControlCharacter { field });
    }
    Ok(text)
}

pub fn one_line(field: &'static str, text: String, most: u32) -> Result<String, Malformed> {
    check_length(field, &text, most)?;
    if text.contains(char::is_control) {
        return Err(Malformed::NotOneLine { field });
    }
    Ok(text)
}

fn check_length(field: &'static str, text: &str, most: u32) -> Result<(), Malformed> {
    let found = text.len();
    if u32::try_from(found).map_or(true, |found| found > most) {
        return Err(Malformed::TextTooLong { field, most, found });
    }
    if text.trim().is_empty() {
        return Err(Malformed::BlankText { field });
    }
    Ok(())
}
