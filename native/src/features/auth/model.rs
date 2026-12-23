#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthPrompt {
    #[default]
    None,
    Phone,
    Code,
    Password,
    Qr,
}
