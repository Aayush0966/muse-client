# Bundled agent skills

Copied unchanged from public repositories (December 2026). Each folder in
`agent-skills/` carries the licence it was published under.

| Skill | Source | Licence |
|---|---|---|
| `caveman`, `caveman-commit` | [JuliusBrussee/caveman](https://github.com/JuliusBrussee/caveman/tree/c1b12c1771c2314a7f2ea0ec7d503f50e323f6c4/skills) | Apache-2.0, © Julius Brussee |
| `ponytail`, `ponytail-review` | [DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail/tree/ebd8654c2c627f721eb8f9c0d1bd4090a29f9e10/skills) | MIT, © DietrichGebert |
| `humanizer` | [blader/humanizer](https://github.com/blader/humanizer/tree/a32f24407364c74c812b43c15926d638bee1e072) | MIT |
| `grilling` | [mattpocock/skills](https://github.com/mattpocock/skills/tree/b2fb44151ea2afdfc7a15b5928eff495285e2dc4/skills/productivity/grilling) | MIT |
| `frontend-design` | [anthropics/skills](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/frontend-design) | Apache-2.0 |
| `internal-comms` | [anthropics/skills](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/internal-comms) | Apache-2.0 |
| `mcp-builder` | [anthropics/skills](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/mcp-builder) | Apache-2.0 |
| `pdf` | [anthropics/skills](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/pdf) | Apache-2.0 |
| `webapp-testing` | [anthropics/skills](https://github.com/anthropics/skills/tree/c82f95bc9d46711013adb11f692bcd915f559ce0/skills/webapp-testing) | Apache-2.0 |
| `receiving-code-review` | [obra/superpowers](https://github.com/obra/superpowers/tree/22f0b463e7a5e579904dd6211a520321035526f7/skills/receiving-code-review) | MIT, © Jesse Vincent |
| `systematic-debugging` | [obra/superpowers](https://github.com/obra/superpowers/tree/22f0b463e7a5e579904dd6211a520321035526f7/skills/systematic-debugging) | MIT, © Jesse Vincent |
| `test-driven-development` | [obra/superpowers](https://github.com/obra/superpowers/tree/22f0b463e7a5e579904dd6211a520321035526f7/skills/test-driven-development) | MIT, © Jesse Vincent |
| `verification-before-completion` | [obra/superpowers](https://github.com/obra/superpowers/tree/22f0b463e7a5e579904dd6211a520321035526f7/skills/verification-before-completion) | MIT, © Jesse Vincent |

The first four rows change how a Muse talks or works, so they start switched
off. Only their instructions are bundled, not the hooks, commands or local
programs their repositories also offer for coding tools.

To update one, copy its folder from the source again and change the commit in
the link. To add your own, drop a folder containing `SKILL.md` into the app's
skills folder (Skills, then Open folder); no rebuild is needed.
