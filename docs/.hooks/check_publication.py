import json
from pathlib import Path
from urllib.parse import urlsplit
from xml.etree import ElementTree

site = Path("site")
urls = [e.text for e in ElementTree.parse(site / "sitemap.xml").findall("{*}url/{*}loc")]
if not urls or len(urls) != len(set(urls)):
    raise SystemExit("Empty or duplicate sitemap entries")
paths = {urlsplit(url).path.lstrip("/") for url in urls}
search = json.loads((site / "search/search_index.json").read_text())
indexed = {item["location"].split("#")[0] for item in search["docs"]}
for path in (
    "",
    "getting-started/quickstart/",
    "reference/product-support/",
    "guides/block-mcp-tool-calls/",
    "guides/detect-mcp-tool-drift/",
    "guides/verify-mcp-decisions-offline/",
    "architecture/ADR-032-MCP-Policy-Obligations-and-Evidence-v2/",
):
    if path not in paths or path not in indexed:
        raise SystemExit(f"Current page missing from sitemap or search: /{path}")
for path in (
    "ROADMAP/",
    "archive/cli-reference-legacy/",
    "architecture/PLAN-ADR-032-MCP-POLICY-ENFORCEMENT-2026q2/",
    "experiments/cross-runtime-drift-2026-05/publication/blog-draft/",
):
    html = (site / path / "index.html").read_text()
    if path in paths or path in indexed or "noindex,follow" not in html:
        raise SystemExit(f"Historical page presented as current: {path}")
