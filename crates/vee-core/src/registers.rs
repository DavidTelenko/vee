use std::collections::HashMap;

/// Content stored inside a Neovim register.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisterContent {
    pub text: String,
    pub linewise: bool,
    pub blockwise: bool,
}

impl RegisterContent {
    pub fn charwise(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            linewise: false,
            blockwise: false,
        }
    }

    pub fn linewise(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            linewise: true,
            blockwise: false,
        }
    }
}

/// Neovim-compatible register bank (`""`, `"0`–`"9`, `"a`–`"z`, `"A`–`"Z`, `"_`, `"+`/`"*`).
#[derive(Debug, Clone, Default)]
pub struct RegisterBank {
    unnamed: RegisterContent,
    yank_zero: RegisterContent,
    numbered: [RegisterContent; 9], // "1 .. "9
    named: HashMap<char, RegisterContent>,
    clipboard: RegisterContent,
}

impl RegisterBank {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_yank(&mut self, reg: Option<char>, content: RegisterContent) {
        if reg == Some('_') {
            return;
        }
        self.unnamed = content.clone();
        self.yank_zero = content.clone();
        if let Some(r) = reg {
            self.write_specific(r, content);
        }
    }

    pub fn set_delete(&mut self, reg: Option<char>, content: RegisterContent) {
        if reg == Some('_') {
            return;
        }
        self.unnamed = content.clone();
        // Push into numbered delete ring "1.."9
        if content.linewise || content.text.contains('\n') {
            for i in (1..9).rev() {
                self.numbered[i] = self.numbered[i - 1].clone();
            }
            self.numbered[0] = content.clone();
        }
        if let Some(r) = reg {
            self.write_specific(r, content);
        }
    }

    fn write_specific(&mut self, reg: char, content: RegisterContent) {
        match reg {
            'a'..='z' => {
                self.named.insert(reg, content);
            }
            'A'..='Z' => {
                let lower = reg.to_ascii_lowercase();
                let entry = self.named.entry(lower).or_default();
                entry.text.push_str(&content.text);
                entry.linewise = entry.linewise || content.linewise;
            }
            '+' | '*' => {
                self.clipboard = content;
            }
            _ => {}
        }
    }

    pub fn get(&self, reg: Option<char>) -> Option<&RegisterContent> {
        match reg {
            None | Some('"') => Some(&self.unnamed),
            Some('_') => None,
            Some('0') => Some(&self.yank_zero),
            Some(c @ '1'..='9') => {
                let idx = (c as usize) - ('1' as usize);
                Some(&self.numbered[idx])
            }
            Some(c @ 'a'..='z') => self.named.get(&c),
            Some(c @ 'A'..='Z') => self.named.get(&c.to_ascii_lowercase()),
            Some('+' | '*') => Some(&self.clipboard),
            _ => Some(&self.unnamed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_named_append_and_blackhole() {
        let mut bank = RegisterBank::new();
        bank.set_yank(Some('a'), RegisterContent::charwise("hello "));
        bank.set_yank(Some('A'), RegisterContent::charwise("world"));
        assert_eq!(bank.get(Some('a')).unwrap().text, "hello world");

        bank.set_delete(Some('_'), RegisterContent::charwise("ignored"));
        assert_eq!(bank.get(None).unwrap().text, "world");
    }
}
