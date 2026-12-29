import test from "node:test";
import assert from "node:assert/strict";
import {
  classifyImageSource,
  formatChecklistAnswer,
  initialChecklistState,
  parseChecklist,
} from "../src/chat/checklist.ts";

test("parseChecklist handles rich checklist objects, per-item inputs, and plain string arrays", () => {
  const spec = parseChecklist(
    JSON.stringify({
      title: "Release checklist",
      subtitle: "Review before shipping",
      items: [
        { id: "tests", label: "Run Rust + TS tests", detail: "cargo test & node --test", checked: true },
        { id: "version", label: "Tag version", input: "v1.4.0", value: "v1.4.1" },
        "Update changelog",
      ],
      notesPlaceholder: "Deployment notes…",
      submitLabel: "Approve & Send",
    }),
  );
  assert.ok(spec);
  assert.equal(spec.title, "Release checklist");
  assert.equal(spec.subtitle, "Review before shipping");
  assert.equal(spec.submitLabel, "Approve & Send");
  assert.equal(spec.items.length, 3);
  assert.equal(spec.items[0].defaultChecked, true);
  assert.equal(spec.items[1].inputPlaceholder, "v1.4.0");
  assert.equal(spec.items[1].defaultInput, "v1.4.1");
  assert.equal(spec.items[2].label, "Update changelog");

  // Raw array shorthand works too.
  const arraySpec = parseChecklist(JSON.stringify(["First step", { title: "Second step", done: true }]));
  assert.ok(arraySpec);
  assert.equal(arraySpec.items.length, 2);
  assert.equal(arraySpec.items[1].defaultChecked, true);

  // Invalid / empty payloads return null so markdown falls back cleanly.
  assert.equal(parseChecklist("not json"), null);
  assert.equal(parseChecklist(JSON.stringify({ items: [] })), null);
});

test("initialChecklistState restores saved state and formatChecklistAnswer produces clean reply", () => {
  const spec = parseChecklist(
    JSON.stringify({
      title: "Sprint sign-off",
      items: [
        { id: "perf", label: "Smooth scrolling", checked: true },
        { id: "env", label: "Target branch", input: { placeholder: "branch name", default: "main" } },
      ],
    }),
  );
  assert.ok(spec);
  const state = initialChecklistState(spec, {
    checked: { perf: true, env: true },
    inputs: { env: "feat/inline-chat" },
    notes: "Ready for release",
  });
  const reply = formatChecklistAnswer(spec, state);
  assert.equal(
    reply,
    [
      "Sprint sign-off (2/2 selected)",
      "- [x] Smooth scrolling",
      "- [x] Target branch: feat/inline-chat",
      "Notes: Ready for release",
    ].join("\n"),
  );
});

test("classifyImageSource supports VM sandbox, bare workspace, local://, https://, data:image/ and blocks traversal/XSS", () => {
  assert.deepEqual(classifyImageSource("sandbox://workspace/plots/chart.png"), {
    kind: "tunnel",
    path: "sandbox://workspace/plots/chart.png",
  });
  assert.deepEqual(classifyImageSource("workspace/out/diagram.svg"), {
    kind: "tunnel",
    path: "sandbox://workspace/out/diagram.svg",
  });
  assert.deepEqual(classifyImageSource("https://vm.metaaivm.com/media/raw/workspace/a%20b.webp"), {
    kind: "tunnel",
    path: "sandbox://workspace/a%20b.webp",
  });
  assert.deepEqual(classifyImageSource("local:///home/user/allowed/photo.jpg"), {
    kind: "tunnel",
    path: "local:///home/user/allowed/photo.jpg",
  });
  assert.deepEqual(classifyImageSource("https://images.example.com/hero.png"), {
    kind: "direct",
    url: "https://images.example.com/hero.png",
  });
  assert.deepEqual(classifyImageSource("data:image/png;base64,iVBORw0KGgo="), {
    kind: "direct",
    url: "data:image/png;base64,iVBORw0KGgo=",
  });

  // Security rejections
  assert.equal(classifyImageSource("javascript:alert(1)"), null);
  assert.equal(classifyImageSource("data:text/html;base64,PHNjcmlwdD4="), null);
  assert.equal(classifyImageSource("sandbox://workspace/../etc/passwd"), null);
  assert.equal(classifyImageSource("sandbox://workspace/%2e%2e/secret"), null);
  assert.equal(classifyImageSource("local:///home/user/../etc/shadow"), null);
});
