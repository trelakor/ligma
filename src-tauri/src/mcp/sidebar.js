// Runs in Figma tabs. While Ligma MCP is on, puts "Ligma MCP" in place of
// Figma's own MCP section in the right panel, so it isn't taken for Figma's:
// a copy of Figma's heading whose chip says whether an AI tool is connected
// and whose button opens Settings at AI tools. Figma only shows its section
// while nothing is selected, and so does this. Ligma sends the status with
// `window.__ligmaMcpSidebar` every couple of seconds (see `push_sidebar` in
// mod.rs), and Figma's section comes back once it's off
(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window || window.__ligmaMcpSidebar) return;
  const ANCHOR = '[data-onboarding-key="design-mode-mcp-agents-panel-callout-target"]';

  const openSettings = () => {
    const url = "https://mcp.ligma.invalid/settings";
    if (navigator.userAgent.includes("Mac")) {
      const frame = document.createElement("iframe");
      frame.style.display = "none";
      frame.src = url;
      document.documentElement.appendChild(frame);
      setTimeout(() => frame.remove(), 1000);
    } else {
      window.open(url, "_blank");
    }
  };

  const style = document.createElement("style");
  style.textContent = `
    ${ANCHOR}:not([data-ligma-mcp]) { display: none !important; }
    [data-ligma-mcp] .ligma-mcp-chip {
      display: inline-flex; align-items: center; height: 16px; padding: 0 4px; border-radius: 5px;
      box-shadow: inset 0 0 0 1px var(--color-border); font-weight: 450;
    }
  `;

  let status = null;
  let root = null;
  let chip = null;
  let chipHolder = null;

  // Figma's own section, copied as it's first seen so this one looks the
  // same, with its heading, chip and button
  const build = (anchor) => {
    root = anchor.cloneNode(true);
    root.removeAttribute("data-onboarding-key");
    root.setAttribute("data-ligma-mcp", "");
    for (const element of root.querySelectorAll("[id]")) element.removeAttribute("id");
    chip = root.querySelector("strong span") ?? root.querySelector("strong");
    chipHolder = root.querySelector("[data-tooltip]:has(strong)");
    const name = [...root.querySelectorAll("i18n-text, span")].find((node) => node.childElementCount === 0 && node.textContent.trim() === "MCP");
    if (!chip) {
      // A heading without Figma's chip, as when it shows something else
      chipHolder = document.createElement("span");
      chipHolder.style.marginLeft = "4px";
      chip = document.createElement("span");
      chip.className = "ligma-mcp-chip";
      chipHolder.append(chip);
      name?.after(chipHolder);
    }
    if (name) name.textContent = "Ligma MCP";
    const button = root.querySelector("button");
    if (button) {
      button.setAttribute("aria-label", "Set up AI tools");
      button.setAttribute("data-tooltip", "Set up AI tools");
      button.addEventListener("click", openSettings);
    }
    // Figma acts on Enter and Space itself, as shortcuts
    root.addEventListener("keydown", (event) => {
      if ((event.key === "Enter" || event.key === " ") && event.target.closest("button")) event.stopPropagation();
    });
    render();
  };

  const render = () => {
    if (!root) return;
    const clients = status?.clients ?? [];
    const named = clients.length === 1 ? `${clients[0]} is connected` : `${clients.length} AI tools are connected`;
    chip.textContent = clients.length ? "Connected" : "Not connected";
    const tip = clients.length
      ? `${named}. AI tools can read this file through Ligma, and edit it once you allow it.`
      : "Connect an AI tool with the button on the right. It shows as connected once it uses a file.";
    chipHolder?.setAttribute("data-tooltip", tip);
    chipHolder?.setAttribute("data-tooltip-type", "text");
  };

  const place = () => {
    if (!status?.on) {
      root?.remove();
      style.remove();
      return;
    }
    if (!style.isConnected) (document.head ?? document.documentElement).append(style);
    const anchor = document.querySelector(`${ANCHOR}:not([data-ligma-mcp])`);
    if (!anchor) {
      root?.remove();
      return;
    }
    if (!root) build(anchor);
    if (anchor.nextElementSibling !== root) anchor.after(root);
  };

  let observer = null;
  let queued = false;
  const watch = () => {
    if (status?.on && !observer) {
      observer = new MutationObserver(() => {
        if (queued) return;
        queued = true;
        requestAnimationFrame(() => {
          queued = false;
          place();
        });
      });
      // The document itself: Figma's page replaces what's in it as it loads
      observer.observe(document, { childList: true, subtree: true });
    } else if (!status?.on && observer) {
      observer.disconnect();
      observer = null;
    }
    place();
  };

  window.__ligmaMcpSidebar = (next) => {
    const changed = JSON.stringify(next) !== JSON.stringify(status);
    status = next;
    watch();
    if (changed) render();
  };
})();
