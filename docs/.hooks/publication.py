"""Keep repository references usable without copying repository files into Pages."""

from pathlib import Path
from subprocess import check_output
from urllib.parse import quote, unquote, urlsplit

from markdown.extensions import Extension
from markdown.treeprocessors import Treeprocessor
from mkdocs.exceptions import PluginError


HISTORICAL = {
    "DEVELOPER_HANDOFF.md",
    "DX-ROADMAP.md",
    "ROADMAP.md",
    "WORKFLOWS-OVERVIEW.md",
    "migration-v1.2.md",
}


def on_files(files, *, config):
    # Publish links to tracked objects only, never local build output or private files.
    repo = Path(config.docs_dir).parent
    paths = check_output(["git", "ls-files", "-z"], cwd=repo).decode().split("\0")
    links.files = {Path(p) for p in paths if p}
    links.dirs = {parent for p in links.files for parent in p.parents}

    destinations = {}
    for file in files:
        if file.inclusion.is_excluded():
            continue
        # Preserve the existing README URLs. The two plans used to be overwritten.
        if file.src_uri in {
            "experiments/cross-runtime-drift-2026-05.md",
            "experiments/runner-vs-otel-overhead-2026-05.md",
        }:
            file.dest_uri = file.src_uri.removesuffix(".md") + "/plan/index.html"
        previous = destinations.setdefault(file.dest_uri, file.src_uri)
        if previous != file.src_uri:
            raise PluginError(f"Two sources for {file.dest_uri}: {previous}, {file.src_uri}")


class RepositoryLinks(Treeprocessor):
    def __init__(self, source, config, tracked):
        super().__init__()
        self.docs = Path(config.docs_dir).resolve()
        self.source = self.docs / source
        self.repo = config.repo_url.rstrip("/")
        self.tracked = tracked

    def run(self, root):
        for link in root.iter("a"):
            url = urlsplit(link.get("href", ""))
            if url.scheme or url.netloc or not url.path:
                continue
            path = unquote(url.path)
            base = self.docs.parent if path.startswith("/") else self.source.parent
            target = (base / path.lstrip("/")).resolve()
            if not target.is_relative_to(self.docs.parent):
                continue
            if target.is_relative_to(self.docs) and not path.startswith("/docs/"):
                if not target.is_dir():
                    continue
                index = next((f for f in ("index.md", "README.md") if (target / f).is_file()), None)
                if index:
                    link.set("href", url._replace(path=path.rstrip("/") + "/" + index).geturl())
                    continue
            relative = target.relative_to(self.docs.parent)
            if relative in self.tracked.files or relative in self.tracked.dirs:
                kind = "tree" if relative in self.tracked.dirs else "blob"
                name = quote(relative.as_posix())
                link.set("href", f"{self.repo}/{kind}/main/" + url._replace(path=name).geturl())


class SourceLinks(Extension):
    def extendMarkdown(self, md):
        # Resolve only actual anchors, before MkDocs validates local links.
        md.treeprocessors.register(self.processor, "assay_source_links", 2)


links = SourceLinks()


def on_config(config):
    config.markdown_extensions.append(links)


def on_page_markdown(markdown, *, page, config, files):
    # MkDocs constructs a new Markdown parser immediately after this event.
    source = page.file.src_uri
    links.processor = RepositoryLinks(source, config, links)
    if (
        source in HISTORICAL
        or source.startswith(("archive/", "superpowers/specs/"))
        or (source.startswith("architecture/PLAN-") and source.endswith(("-2026q1.md", "-2026q2.md")))
        or (source.startswith("experiments/") and "/publication/" in source and source.endswith("-draft.md"))
    ):
        page.meta["historical"] = True
        page.meta.setdefault("search", {})["exclude"] = True
