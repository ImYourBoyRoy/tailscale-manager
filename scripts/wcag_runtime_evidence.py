#!/usr/bin/env python3
"""Rendered-state accessibility evidence producer for Tailscale Manager.

This adapter is intentionally narrower than axe-core. It validates deterministic
DOM, ARIA, target-size policy, and tab-widget behavior against
an actual rendered Svelte build. It emits WCAG Auditor native evidence JSON.
"""

from __future__ import annotations

import contextlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import threading
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
RUNTIME_DIR = ROOT / ".wcag-runtime"
CHROMIUM = os.environ.get("WCAG_AUDITOR_CHROMIUM_PATH", "/usr/bin/chromium")
TAB_IDS = [
    "tab-dashboard",
    "tab-devices",
    "tab-exitnodes",
    "tab-features",
    "tab-netcheck",
    "tab-account",
    "tab-updates",
    "tab-mcp",
]

DOM_PROBE = r"""() => {
  const isVisible = (element) => {
    const style = getComputedStyle(element);
    const rect = element.getBoundingClientRect();
    return style.display !== 'none' && style.visibility !== 'hidden' &&
      Number(style.opacity) !== 0 && rect.width > 0 && rect.height > 0;
  };
  const selector = (element) => {
    if (element.id) return `#${CSS.escape(element.id)}`;
    const parts = [];
    for (let node = element; node && node.nodeType === 1 && parts.length < 5; node = node.parentElement) {
      let part = node.tagName.toLowerCase();
      if (node.classList.length) {
        part += `.${[...node.classList].slice(0, 2).map(CSS.escape).join('.')}`;
      }
      parts.unshift(part);
    }
    return parts.join(' > ');
  };
  const accessibleName = (element) => {
    const labelledBy = (element.getAttribute('aria-labelledby') || '')
      .split(/\s+/).filter(Boolean)
      .map((id) => document.getElementById(id)?.textContent || '').join(' ').trim();
    return (element.getAttribute('aria-label') || labelledBy ||
      element.getAttribute('title') || element.innerText || element.value || '').trim();
  };
  const interactiveSelector = [
    'button', 'a[href]', 'input:not([type="hidden"])', 'select', 'textarea',
    '[role="button"]', '[role="tab"]', '[role="switch"]',
    '[tabindex]:not([tabindex="-1"])'
  ].join(',');
  const interactive = [...document.querySelectorAll(interactiveSelector)].filter(isVisible);
  const unnamed = interactive.filter((element) => !accessibleName(element)).map((element) => ({
    selector: selector(element),
    tag: element.tagName.toLowerCase(),
    role: element.getAttribute('role')
  }));
  const undersized = interactive.map((element) => {
    const rect = element.getBoundingClientRect();
    return {
      selector: selector(element),
      name: accessibleName(element),
      width: Math.round(rect.width * 10) / 10,
      height: Math.round(rect.height * 10) / 10
    };
  }).filter((item) => item.width < 44 || item.height < 44);

  const ids = {};
  document.querySelectorAll('[id]').forEach((element) => {
    ids[element.id] ??= [];
    ids[element.id].push(selector(element));
  });
  const duplicateIds = Object.entries(ids)
    .filter(([, locations]) => locations.length > 1)
    .map(([id, locations]) => ({ id, locations }));

  const invalidReferences = [];
  for (const element of document.querySelectorAll('[aria-controls],[aria-labelledby],[aria-describedby]')) {
    for (const attribute of ['aria-controls', 'aria-labelledby', 'aria-describedby']) {
      const value = element.getAttribute(attribute);
      if (!value) continue;
      for (const id of value.trim().split(/\s+/)) {
        if (!document.getElementById(id)) {
          invalidReferences.push({ selector: selector(element), attribute, id, name: accessibleName(element) });
        }
      }
    }
  }

  const tablists = [...document.querySelectorAll('[role="tablist"]')].filter(isVisible).map((list, index) => {
    const tabs = [...list.querySelectorAll('[role="tab"]')].filter(isVisible);
    return {
      index,
      name: accessibleName(list) || `tablist-${index + 1}`,
      tabs: tabs.map((tab) => ({
        name: accessibleName(tab),
        selector: selector(tab),
        selected: tab.getAttribute('aria-selected'),
        tabIndex: tab.tabIndex,
        controls: tab.getAttribute('aria-controls')
      }))
    };
  });

  return {
    title: document.title,
    lang: document.documentElement.lang,
    mainCount: document.querySelectorAll('main').length,
    interactiveCount: interactive.length,
    unnamed,
    undersized,
    duplicateIds,
    invalidReferences,
    tablists,
    horizontalOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
    scrollWidth: document.documentElement.scrollWidth,
    clientWidth: document.documentElement.clientWidth
  };
}"""


def finding(
    rule_id: str,
    title: str,
    outcome: str,
    severity: str,
    *,
    description: str = "",
    evidence: Any = None,
    remediation: str = "",
    standards: list[dict[str, str]] | None = None,
    target: dict[str, Any] | None = None,
    confidence: str = "high",
    automation: str = "automatic",
    tags: list[str] | None = None,
) -> dict[str, Any]:
    return {
        "ruleId": rule_id,
        "ruleVersion": "1.0.0",
        "title": title,
        "description": description,
        "outcome": outcome,
        "severity": severity,
        "confidence": confidence,
        "automation": automation,
        "target": target or {"routeOrScene": "tailscale-manager"},
        "standards": standards or [],
        "evidence": evidence,
        "remediation": remediation,
        "tags": ["tailscale-manager", "rendered-runtime", *(tags or [])],
    }


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, _format: str, *_args: object) -> None:
        return


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


@contextlib.contextmanager
def runtime_server():
    port = free_port()
    handler = lambda *args, **kwargs: QuietHandler(*args, directory=str(RUNTIME_DIR), **kwargs)
    server = ThreadingHTTPServer(("127.0.0.1", port), handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield f"http://127.0.0.1:{port}/"
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)


def build_runtime() -> dict[str, Any]:
    result = subprocess.run(
        ["node", "scripts/build_wcag_runtime.mjs"],
        cwd=ROOT,
        text=True,
        capture_output=True,
        timeout=120,
        check=False,
    )
    if result.returncode != 0:
        raise RuntimeError(f"Runtime build failed: {result.stderr[-4000:]}")
    return {
        "builder": "Svelte compiler + esbuild",
        "iconStrategy": "decorative Lucide components replaced by size-preserving aria-hidden stubs because the supplied offline node_modules omitted @lucide/svelte/dist",
        "stdout": result.stdout.strip(),
    }


def inspect_tab_keyboard(page, state: str) -> list[dict[str, Any]]:
    failures = []
    tablists = page.locator('[role="tablist"]')
    for index in range(tablists.count()):
        tablist = tablists.nth(index)
        if not tablist.is_visible():
            continue
        tabs = tablist.locator('[role="tab"]')
        visible_tabs = [tabs.nth(i) for i in range(tabs.count()) if tabs.nth(i).is_visible()]
        if len(visible_tabs) < 2:
            continue
        selected_index = next(
            (i for i, tab in enumerate(visible_tabs) if tab.get_attribute("aria-selected") == "true"),
            0,
        )
        selected = visible_tabs[selected_index]
        selected.focus()
        before = page.evaluate("document.activeElement && (document.activeElement.id || document.activeElement.textContent.trim())")
        page.keyboard.press("ArrowRight")
        after = page.evaluate("document.activeElement && (document.activeElement.id || document.activeElement.textContent.trim())")
        if before == after:
            failures.append({
                "state": state,
                "tablistIndex": index,
                "tablistName": tablist.get_attribute("aria-label") or f"tablist-{index + 1}",
                "focusedBefore": before,
                "focusedAfter": after,
            })
    return failures


def run() -> dict[str, Any]:
    build_metadata = build_runtime()
    try:
        from playwright.sync_api import sync_playwright
    except ImportError as error:
        raise RuntimeError("Python package playwright is required for this project runtime adapter") from error

    findings: list[dict[str, Any]] = []
    states: list[dict[str, Any]] = []
    console_errors: list[str] = []
    page_errors: list[str] = []

    with runtime_server() as url, sync_playwright() as playwright:
        browser = playwright.chromium.launch(
            headless=True,
            executable_path=CHROMIUM,
            args=["--no-sandbox"],
        )
        page = browser.new_page(viewport={"width": 950, "height": 830})
        page.on("console", lambda message: console_errors.append(message.text) if message.type == "error" else None)
        page.on("pageerror", lambda error: page_errors.append(str(error)))
        page.goto(url, wait_until="networkidle")
        page.wait_for_timeout(500)

        state_ids = ["dashboard", "devices", "exitnodes", "features", "netcheck", "account", "updates", "mcp"]
        all_undersized: dict[tuple[str, float, float], dict[str, Any]] = {}
        all_invalid_references: dict[tuple[str, str, str], dict[str, Any]] = {}
        all_unnamed: dict[str, dict[str, Any]] = {}
        duplicate_ids: dict[str, dict[str, Any]] = {}
        roving_failures: list[dict[str, Any]] = []
        arrow_failures: list[dict[str, Any]] = []

        for tab_id, state in zip(TAB_IDS, state_ids, strict=True):
            page.locator(f"#{tab_id}").click()
            page.wait_for_timeout(120)
            result = page.evaluate(DOM_PROBE)
            result["state"] = state
            states.append(result)
            for item in result["undersized"]:
                all_undersized[(item["name"], item["width"], item["height"])] = {**item, "state": state}
            for item in result["invalidReferences"]:
                all_invalid_references[(item["selector"], item["attribute"], item["id"])] = {**item, "state": state}
            for item in result["unnamed"]:
                all_unnamed[item["selector"]] = {**item, "state": state}
            for item in result["duplicateIds"]:
                duplicate_ids[item["id"]] = {**item, "state": state}
            for tablist in result["tablists"]:
                tabbable = [tab for tab in tablist["tabs"] if tab["tabIndex"] >= 0]
                if len(tabbable) != 1:
                    roving_failures.append({
                        "state": state,
                        "tablist": tablist["name"],
                        "tabCount": len(tablist["tabs"]),
                        "sequentialTabStops": len(tabbable),
                        "tabs": tablist["tabs"],
                    })
            arrow_failures.extend(inspect_tab_keyboard(page, state))

        if all_unnamed:
            findings.append(finding(
                "tailscale-runtime/interactive-accessible-name",
                "Rendered interactive controls expose accessible names",
                "failed",
                "serious",
                description="One or more visible interactive controls had no determinable accessible name.",
                evidence=list(all_unnamed.values()),
                remediation="Provide visible text, aria-label, or a valid aria-labelledby relationship.",
                standards=[{"document": "WCAG 2.2", "requirement": "4.1.2 Name, Role, Value", "level": "A", "mapping": "secondary"}],
            ))
        else:
            findings.append(finding(
                "tailscale-runtime/interactive-accessible-name",
                "Rendered interactive controls expose accessible names",
                "passed",
                "serious",
                evidence={"states": len(states), "controlsInDashboard": states[0]["interactiveCount"]},
                standards=[{"document": "WCAG 2.2", "requirement": "4.1.2 Name, Role, Value", "level": "A", "mapping": "secondary"}],
            ))

        findings.append(finding(
            "tailscale-runtime/id-unique",
            "Rendered IDs remain unique in every tested state",
            "failed" if duplicate_ids else "passed",
            "serious",
            evidence=list(duplicate_ids.values()) if duplicate_ids else {"states": len(states)},
            remediation="Make every rendered id unique within the document." if duplicate_ids else "",
            standards=[{"document": "INTERNAL", "requirement": "dom-id-integrity", "mapping": "policy"}],
        ))

        findings.append(finding(
            "tailscale-runtime/aria-reference-integrity",
            "ARIA ID references resolve in every rendered state",
            "failed" if all_invalid_references else "passed",
            "serious",
            description="Inactive navigation tabs reference tabpanel IDs that are removed from the DOM." if all_invalid_references else "",
            evidence=list(all_invalid_references.values()) if all_invalid_references else {"states": len(states)},
            remediation="Keep associated tabpanels in the DOM and hide inactive panels, or remove/replace stale aria-controls relationships.",
            standards=[
                {"document": "WCAG 2.2", "requirement": "4.1.2 Name, Role, Value", "level": "A", "mapping": "secondary"},
                {"document": "WAI-ARIA 1.2", "requirement": "ID reference integrity", "mapping": "secondary"},
            ],
            tags=["aria"],
        ))

        findings.append(finding(
            "tailscale-runtime/target-size-enhanced-policy",
            "Interactive targets meet the 44 by 44 CSS pixel enhanced policy",
            "failed" if all_undersized else "passed",
            "moderate",
            description="The rendered UI contains controls below the project 44×44 pointer-target policy." if all_undersized else "",
            evidence={"minimum": 44, "controls": list(all_undersized.values())},
            remediation="Increase the clickable box to at least 44×44 CSS pixels or document a criterion exception with manual evidence.",
            standards=[
                {"document": "WCAG 2.2", "requirement": "2.5.5 Target Size (Enhanced)", "level": "AAA", "mapping": "secondary"},
                {"document": "INTERNAL", "requirement": "44px-pointer-target", "mapping": "policy"},
            ],
            tags=["pointer", "geometry"],
        ))

        findings.append(finding(
            "tailscale-runtime/tab-roving-focus",
            "Tab widgets expose one sequential tab stop",
            "failed" if roving_failures else "passed",
            "moderate",
            description="Each ARIA tablist should use roving tabindex so only the active tab is in sequential focus order." if roving_failures else "",
            evidence=roving_failures or {"states": len(states)},
            remediation="Set tabindex=0 on the active tab, tabindex=-1 on inactive tabs, and update it when selection changes.",
            standards=[{"document": "WAI-ARIA APG", "requirement": "Tabs keyboard interaction", "mapping": "policy"}],
            tags=["keyboard", "tabs"],
        ))

        findings.append(finding(
            "tailscale-runtime/tab-arrow-navigation",
            "Tab widgets support arrow-key navigation",
            "failed" if arrow_failures else "passed",
            "moderate",
            description="ArrowRight did not move focus within one or more rendered tablists." if arrow_failures else "",
            evidence=arrow_failures or {"states": len(states)},
            remediation="Implement Left/Right Arrow, Home, and End behavior for horizontal ARIA tablists.",
            standards=[
                {"document": "WCAG 2.2", "requirement": "2.1.1 Keyboard", "level": "A", "mapping": "secondary"},
                {"document": "WAI-ARIA APG", "requirement": "Tabs keyboard interaction", "mapping": "policy"},
            ],
            tags=["keyboard", "tabs"],
        ))

        dashboard = states[0]
        document_failures = []
        if not dashboard["lang"]:
            document_failures.append("html element has no lang")
        if not dashboard["title"]:
            document_failures.append("document has no title")
        if dashboard["mainCount"] != 1:
            document_failures.append(f"expected one main landmark, found {dashboard['mainCount']}")
        findings.append(finding(
            "tailscale-runtime/document-foundations",
            "Document language, title, and main landmark are present",
            "failed" if document_failures else "passed",
            "serious",
            evidence={"failures": document_failures, "lang": dashboard["lang"], "title": dashboard["title"], "mainCount": dashboard["mainCount"]},
            remediation="Provide one main landmark, a non-empty title, and the document language.",
            standards=[
                {"document": "WCAG 2.2", "requirement": "2.4.2 Page Titled", "level": "A", "mapping": "secondary"},
                {"document": "WCAG 2.2", "requirement": "3.1.1 Language of Page", "level": "A", "mapping": "secondary"},
            ],
        ))

        findings.append(finding(
            "tailscale-runtime/native-reflow-verification",
            "Native WebView zoom and reflow require release-binary verification",
            "untested",
            "moderate",
            description="The Tauri window declares a 950 CSS pixel minimum width. Browser emulation alone cannot prove 400% zoom and native WebView reflow behavior.",
            evidence={"tauriMinWidth": 950, "browserStatesTested": len(states)},
            remediation="Test the release binary at 200% and 400% zoom and record whether content reflows without two-dimensional scrolling or loss of functionality.",
            standards=[{"document": "WCAG 2.2", "requirement": "1.4.10 Reflow", "level": "AA", "mapping": "secondary"}],
            automation="semi-automatic",
            confidence="high",
            tags=["manual-review", "tauri"],
        ))

        browser.close()

    filtered_console_errors = [
        message for message in console_errors
        if "fonts.googleapis.com" not in message and "favicon" not in message and "404" not in message
    ]
    if page_errors or filtered_console_errors:
        findings.append(finding(
            "tailscale-runtime/page-execution",
            "Rendered application executes without page errors",
            "executionError",
            "serious",
            evidence={"pageErrors": page_errors, "consoleErrors": filtered_console_errors},
            remediation="Correct runtime exceptions and failed required resources before trusting accessibility evidence.",
            standards=[{"document": "INTERNAL", "requirement": "runtime-execution", "mapping": "policy"}],
        ))
    else:
        findings.append(finding(
            "tailscale-runtime/page-execution",
            "Rendered application executes without page errors",
            "passed",
            "serious",
            evidence={"ignoredExternalFontErrors": len(console_errors) - len(filtered_console_errors)},
            standards=[{"document": "INTERNAL", "requirement": "runtime-execution", "mapping": "policy"}],
        ))

    return {
        "schemaVersion": 1,
        "producer": {
            "name": "tailscale-manager-rendered-evidence",
            "version": "1.0.0",
            "kind": "playwright-rendered-policy",
        },
        "surfaceCount": len(states),
        "metadata": {
            "browser": CHROMIUM,
            "viewport": {"width": 950, "height": 830},
            "states": [state["state"] for state in states],
            "runtimeBuild": build_metadata,
            "scopeBoundary": "Project-specific rendered probes; not axe-core and not a standalone WCAG conformance determination.",
        },
        "findings": findings,
    }


def main() -> int:
    try:
        document = run()
    except Exception as error:  # command adapter converts nonzero exit to execution evidence
        print(f"WCAG runtime evidence failed: {error}", file=sys.stderr)
        return 2
    json.dump(document, sys.stdout, separators=(",", ":"))
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
