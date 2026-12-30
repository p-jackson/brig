use crate::Malformed;

pub fn plain_text(field: &'static str, text: String, most: u32) -> Result<String, Malformed> {
    if u32::try_from(text.len()).map_or(true, |found| found > most) {
        let found = text.len();
        return Err(Malformed::TextTooLong { field, most, found });
    }
    if text.trim().is_empty() {
        return Err(Malformed::BlankText { field });
    }
    if text.contains(|character: char| character.is_control() && !matches!(character, '\n' | '\t'))
    {
        return Err(Malformed::ControlCharacter { field });
    }
    Ok(text)
}
