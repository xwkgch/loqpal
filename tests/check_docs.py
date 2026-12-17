"""Check published links, bilingual examples and command coverage against Clap."""
from pathlib import Path
import re
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
if len(sys.argv) > 1:
    root = Path(sys.argv[1]).resolve()
binary = root / ("bin/loqpal" if len(sys.argv) > 1 else "target/release/loqpal")
zh, en = root / "docs/zh-CN", root / "docs/en"
pages = {p.name for p in zh.glob("*.md")}
assert pages == {p.name for p in en.glob("*.md")} and "cli.md" in pages, "Missing translation"
pairs = [(root / "README.md", root / "README.en.md")] + [(zh / name, en / name) for name in sorted(pages)]
for left, right in pairs:
    a, b = left.read_text(), right.read_text()
    for file, text in [(left, a), (right, b)]:
        for link in re.findall(r"\[[^\]]+\]\(([^)]+)\)", text):
            if "://" not in link and not link.startswith("#"):
                path = (file.parent / link.split("#")[0]).resolve()
                assert path.is_relative_to(root) and path.is_file(), (file, link)
    for pattern in (r"```bash\n(.*?)\n```", r"`([^`\n]+)`"):
        examples = [sorted(re.findall(pattern, doc, re.S)) for doc in (a, b)]
        assert examples[0] == examples[1], f"Examples differ in {left} and {right}"

manual = (en / "cli.md").read_text()
pending = [()]
checked = 0
while pending:
    args = pending.pop()
    help_text = subprocess.check_output([binary, *args, "--help"], text=True)
    if args:
        command = " ".join(("loqpal", *args))
        assert re.search(r"\b" + re.escape(command) + r"(?=[\s`])", manual), command
        checked += 1
    if "Commands:\n" in help_text:
        section = help_text.split("Commands:\n", 1)[1].split("\n\n", 1)[0]
        for child in re.findall(r"^  ([a-z][\w-]*)\s", section, re.M):
            if child != "help":
                pending.append((*args, child))
assert checked, "CLI help format changed"
print(f"PASS {len(pairs)} bilingual page pairs, local links and {checked} public commands")
