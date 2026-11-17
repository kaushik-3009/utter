//! Note templates: the shape of the AI notes for different kinds of meetings.

pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Markdown sections and what goes in each.
    pub sections: &'static str,
}

pub const TEMPLATES: &[Template] = &[
    Template {
        id: "general",
        name: "General meeting",
        description: "Summary, key points, decisions, action items.",
        sections: "## Summary\n2–4 sentences: what the meeting was about and where it landed.\n\
## Key points\n- the important discussion points\n\
## Decisions\n- what was decided\n\
## Action items\n- [ ] task — owner (if mentioned) — due (if mentioned)\n\
## Open questions\n- unresolved questions and follow-ups",
    },
    Template {
        id: "one_on_one",
        name: "1:1",
        description: "Updates, wins, blockers, feedback, next steps.",
        sections: "## Summary\n1–2 sentences.\n\
## Updates & wins\n- progress and good news\n\
## Blockers & concerns\n- what's in the way\n\
## Feedback\n- feedback given or received, both directions\n\
## Career & growth\n- only if discussed\n\
## Action items\n- [ ] task — owner",
    },
    Template {
        id: "standup",
        name: "Standup",
        description: "Per-person yesterday / today / blockers.",
        sections: "## Summary\nOne sentence on the team's state.\n\
## Updates\nFor each person (or \"Me\" / \"Them\" if names are unknown): **Name** — done · doing next · blockers\n\
## Blockers needing help\n- blocker — who can help\n\
## Action items\n- [ ] task — owner",
    },
    Template {
        id: "customer_call",
        name: "Customer / sales call",
        description: "Their needs, pain points, objections, next steps.",
        sections: "## Summary\nWho they are and where the deal/relationship stands.\n\
## Their goals & needs\n- what they want to achieve\n\
## Pain points\n- current problems, in their words where possible\n\
## Objections & concerns\n- pricing, timing, competitors, risks\n\
## Budget, timeline & decision process\n- only what was actually said\n\
## Next steps\n- [ ] task — owner — date",
    },
    Template {
        id: "interview",
        name: "Interview",
        description: "Candidate background, strengths, concerns, signal.",
        sections: "## Summary\nRole and overall impression in 2–3 sentences.\n\
## Background\n- relevant experience mentioned\n\
## Strengths\n- with evidence from the conversation\n\
## Concerns\n- with evidence\n\
## Notable answers\n- question → gist of the answer\n\
## Follow-ups\n- [ ] what to check or ask next",
    },
    Template {
        id: "user_research",
        name: "User research",
        description: "Context, jobs to be done, pains, quotes, insights.",
        sections: "## Participant context\n- role, setup, relevant habits\n\
## Jobs to be done\n- what they're trying to get done\n\
## Pain points\n- frictions and workarounds\n\
## Memorable quotes\n> short verbatim quotes\n\
## Insights & opportunities\n- what this means for the product",
    },
    Template {
        id: "lecture",
        name: "Lecture / class",
        description: "Concepts, definitions, examples, things to review.",
        sections: "## Overview\nTopic and the big idea.\n\
## Key concepts\n- concept — short explanation\n\
## Definitions & formulas\n- term: definition\n\
## Examples\n- worked examples mentioned\n\
## To review\n- [ ] things to study or clarify",
    },
    Template {
        id: "brainstorm",
        name: "Brainstorm",
        description: "Problem, ideas grouped by theme, favourites, next steps.",
        sections: "## Problem\nWhat we were solving for.\n\
## Ideas\nGrouped by theme, one bullet per idea.\n\
## Favourites\n- ideas with the most energy, and why\n\
## Next steps\n- [ ] task — owner",
    },
];

pub fn by_id(id: &str) -> &'static Template {
    TEMPLATES
        .iter()
        .find(|t| t.id == id)
        .unwrap_or(&TEMPLATES[0])
}

/// The section instructions to send to the AI for a template id.
pub fn sections_for(id: &str, custom: &str) -> String {
    if id == "custom" && !custom.trim().is_empty() {
        custom.trim().to_string()
    } else {
        by_id(id).sections.to_string()
    }
}

pub fn name_for(id: &str) -> &'static str {
    if id == "custom" {
        "My template"
    } else {
        by_id(id).name
    }
}
