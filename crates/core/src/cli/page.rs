use super::help::HelpFormat;

pub struct Page<'a> {
    pub summary: String,
    pub usage: &'a str,
    pub sections: Vec<Section<'a>>,
}

pub struct Section<'a> {
    pub title: String,
    pub lines: Vec<&'a str>,
}

pub struct Item<'a> {
    pub head: &'a str,
    pub details: Vec<&'a str>,
}

impl Item<'_> {
    pub fn description(&self) -> String {
        join_lines(&self.details)
    }
}

fn join_lines(lines: &[&str]) -> String {
    lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl<'a> Page<'a> {
    pub fn parse(format: HelpFormat, text: &'a str) -> Option<Self> {
        let lines: Vec<&str> = text.lines().collect();
        let (start, usage, end) = match format {
            HelpFormat::Cobra => lines.windows(2).enumerate().find_map(|(i, pair)| {
                let is_usage = matches!(pair[0], "USAGE" | "Usage:") && pair[1].starts_with("  ");
                is_usage.then(|| (i, pair[1].trim(), i + 2))
            })?,
            HelpFormat::Clap => lines.iter().enumerate().find_map(|(i, line)| {
                let usage = line.strip_prefix("Usage: ")?;
                Some((i, usage.trim(), i + 1))
            })?,
        };
        let intro: Vec<&str> = lines[..start]
            .iter()
            .copied()
            .skip_while(|line| line.trim().is_empty())
            .take_while(|line| !line.trim().is_empty())
            .collect();
        Some(Self {
            summary: join_lines(&intro),
            usage,
            sections: sections(&lines[end..]),
        })
    }

    pub fn items(&self, wanted: impl Fn(&str) -> bool) -> Vec<Item<'a>> {
        self.sections
            .iter()
            .filter(|section| wanted(&section.title))
            .flat_map(|section| items(&section.lines))
            .collect()
    }
}

fn sections<'a>(lines: &[&'a str]) -> Vec<Section<'a>> {
    let mut sections: Vec<Section<'a>> = Vec::new();
    for &line in lines {
        if line.starts_with(|c: char| !c.is_whitespace()) {
            sections.push(Section {
                title: line.trim_end().trim_end_matches(':').to_lowercase(),
                lines: Vec::new(),
            });
        } else if let Some(section) = sections.last_mut() {
            section.lines.push(line);
        }
    }
    sections
}

fn items<'a>(lines: &[&'a str]) -> Vec<Item<'a>> {
    let mut items: Vec<Item<'a>> = Vec::new();
    for &line in lines {
        let body = line.trim_start();
        let indent = line.len() - body.len();
        let starts_item = indent == 2 || (body.starts_with('-') && indent <= 6);
        if starts_item && !body.is_empty() {
            let (head, details) = body.split_once("  ").unwrap_or((body, ""));
            items.push(Item {
                head: head.trim_end(),
                details: vec![details],
            });
        } else if let Some(item) = items.last_mut() {
            item.details.push(line);
        }
    }
    items
}
