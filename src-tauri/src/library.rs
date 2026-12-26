// The tools and skills that ship with the app (src-tauri/library). They are
// copied into the user's folders so they can be read and edited.

pub(crate) const SKILLS: &[(&str, &str)] = &[
    ("ask-first.md", include_str!("../library/skills/ask-first.md")),
    ("deep-research.md", include_str!("../library/skills/deep-research.md")),
    ("fill-forms.md", include_str!("../library/skills/fill-forms.md")),
    ("hyprland-desktop.md", include_str!("../library/skills/hyprland-desktop.md")),
    ("muse-client.md", include_str!("../library/skills/muse-client.md")),
    ("safe-browsing.md", include_str!("../library/skills/safe-browsing.md")),
    ("software-engineering.md", include_str!("../library/skills/software-engineering.md")),
    ("web-research.md", include_str!("../library/skills/web-research.md")),
];

/// Skills from public repositories, unchanged, each in its own folder with its
/// licence. Where each came from: library/agent-skills.md.
pub(crate) const AGENT_SKILLS: &[(&str, &str)] = &[
    ("caveman/LICENSE.txt", include_str!("../library/agent-skills/caveman/LICENSE.txt")),
    ("caveman/NOTICE.txt", include_str!("../library/agent-skills/caveman/NOTICE.txt")),
    ("caveman/SKILL.md", include_str!("../library/agent-skills/caveman/SKILL.md")),
    ("ponytail/LICENSE.txt", include_str!("../library/agent-skills/ponytail/LICENSE.txt")),
    ("ponytail/SKILL.md", include_str!("../library/agent-skills/ponytail/SKILL.md")),
    ("ponytail-review/LICENSE.txt", include_str!("../library/agent-skills/ponytail-review/LICENSE.txt")),
    ("ponytail-review/SKILL.md", include_str!("../library/agent-skills/ponytail-review/SKILL.md")),
    ("frontend-design/LICENSE.txt", include_str!("../library/agent-skills/frontend-design/LICENSE.txt")),
    ("frontend-design/SKILL.md", include_str!("../library/agent-skills/frontend-design/SKILL.md")),
    ("receiving-code-review/LICENSE.txt", include_str!("../library/agent-skills/receiving-code-review/LICENSE.txt")),
    ("receiving-code-review/SKILL.md", include_str!("../library/agent-skills/receiving-code-review/SKILL.md")),
    ("systematic-debugging/LICENSE.txt", include_str!("../library/agent-skills/systematic-debugging/LICENSE.txt")),
    ("systematic-debugging/SKILL.md", include_str!("../library/agent-skills/systematic-debugging/SKILL.md")),
    ("systematic-debugging/condition-based-waiting-example.ts", include_str!("../library/agent-skills/systematic-debugging/condition-based-waiting-example.ts")),
    ("systematic-debugging/condition-based-waiting.md", include_str!("../library/agent-skills/systematic-debugging/condition-based-waiting.md")),
    ("systematic-debugging/defense-in-depth.md", include_str!("../library/agent-skills/systematic-debugging/defense-in-depth.md")),
    ("systematic-debugging/find-polluter.sh", include_str!("../library/agent-skills/systematic-debugging/find-polluter.sh")),
    ("systematic-debugging/root-cause-tracing.md", include_str!("../library/agent-skills/systematic-debugging/root-cause-tracing.md")),
    ("test-driven-development/LICENSE.txt", include_str!("../library/agent-skills/test-driven-development/LICENSE.txt")),
    ("test-driven-development/SKILL.md", include_str!("../library/agent-skills/test-driven-development/SKILL.md")),
    ("test-driven-development/writing-good-tests.md", include_str!("../library/agent-skills/test-driven-development/writing-good-tests.md")),
    ("verification-before-completion/LICENSE.txt", include_str!("../library/agent-skills/verification-before-completion/LICENSE.txt")),
    ("verification-before-completion/SKILL.md", include_str!("../library/agent-skills/verification-before-completion/SKILL.md")),
    ("webapp-testing/LICENSE.txt", include_str!("../library/agent-skills/webapp-testing/LICENSE.txt")),
    ("webapp-testing/SKILL.md", include_str!("../library/agent-skills/webapp-testing/SKILL.md")),
    ("webapp-testing/examples/console_logging.py", include_str!("../library/agent-skills/webapp-testing/examples/console_logging.py")),
    ("webapp-testing/examples/element_discovery.py", include_str!("../library/agent-skills/webapp-testing/examples/element_discovery.py")),
    ("webapp-testing/examples/static_html_automation.py", include_str!("../library/agent-skills/webapp-testing/examples/static_html_automation.py")),
    ("webapp-testing/scripts/with_server.py", include_str!("../library/agent-skills/webapp-testing/scripts/with_server.py")),
];

/// The GitHub repository a bundled skill came from.
pub(crate) const SOURCES: &[(&str, &str)] = &[
    ("caveman", "JuliusBrussee/caveman"),
    ("ponytail", "DietrichGebert/ponytail"),
    ("ponytail-review", "DietrichGebert/ponytail"),
    ("receiving-code-review", "obra/superpowers"),
    ("systematic-debugging", "obra/superpowers"),
    ("test-driven-development", "obra/superpowers"),
    ("verification-before-completion", "obra/superpowers"),
    ("frontend-design", "anthropics/skills"),
    ("webapp-testing", "anthropics/skills"),
];

/// Skills that change how a Muse talks or works. They start switched off.
pub(crate) const OPT_IN: &[&str] = &["caveman", "ponytail", "ponytail-review"];
