// Browse only explicitly expanded branches. Limit retained aliases and depth, including cyclic UA graphs.
export function createTree({ $, t, label, call, enqueue, notice, setRefresh }) {
  const view = $("tree")
  const maxNodes = 1500, maxDepth = 32
  let root, active, visible, loaded, pending
  const paths = {
    branch: "M2 5h6l2 2h8v9H2z",
    item: "M2 10h4l3-6 3 12 3-6h3",
    arrow: "m7 4 6 6-6 6"
  }
  function icon(kind) {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg")
    svg.setAttribute("viewBox", "0 0 20 20")
    const path = document.createElementNS(svg.namespaceURI, "path")
    path.setAttribute("d", paths[kind])
    svg.append(path)
    return svg
  }

  function reset() {
    active = pending = null
    root = { level: 0, open: true, children: [], loaded: false }
    visible = []
    loaded = 0
    render()
  }

  async function load(parent, offset = 0) {
    if (loaded >= maxNodes || parent.level >= maxDepth) return notice(t("TreeLimit"), true)
    const limit = Math.min(maxNodes - loaded, PAGE_SIZE)
    pending = parent
    render()
    try {
      const args = parent.node ? { node: parent.node } : {}
      const result = await call("ui_browse", { ...args, offset, limit })
      const known = new Set(parent.children.map(n => n.node))
      for (const [node, name, kind, hasChildren] of result.rows.slice(0, limit)) {
        if (node && known.has(node)) continue
        known.add(node)
        parent.children.push({
          node, name, kind, parent, level: parent.level + 1,
          branch: node && (kind === "branch" || hasChildren), children: []
        })
        loaded++
      }
      parent.next = result.next
      parent.loaded = parent.open = true
      if (!active && parent === root) active = parent.children[0]
    } finally {
      pending = null
      render()
    }
  }

  function expand(item) {
    if (!item?.branch) return
    if (!item.loaded) return enqueue(() => load(item))
    item.open = !item.open
    render()
  }

  function add(item) {
    if (!item || pending) return
    if (!item.node) return notice(t("NodeLimit"), true)
    enqueue(async () => {
      const args = item.kind === "branch" ? { folder: item.node } : { nodes: [item.node] }
      const result = await call("ui_watch", { ...args, limit: 0 })
      const errors = result.browse_errors || 0
      notice(t("Added", result.added, errors) + (result.capped ? " " + t("Capped") : ""), !!errors || result.capped)
      setRefresh()
    })
  }

  function choose(item) {
    if (!item) return
    active = item
    const index = visible.indexOf(item)
    const current = view.querySelector("[aria-selected=true]")
    current?.setAttribute("aria-selected", "false")
    const el = $("t" + index)
    el?.setAttribute("aria-selected", "true")
    if (el) view.setAttribute("aria-activedescendant", el.id)
    else view.removeAttribute("aria-activedescendant")
    $("add").disabled = !el || !item.node || !!pending
    label($("add"), item.kind === "branch" ? "AddFolder" : "AddWatchCtx")
  }

  function render() {
    const needle = $("treeSearch").value.trim().toLowerCase()
    const content = document.createDocumentFragment()
    visible = []
    function visit(parent) {
      for (const item of parent.children) {
        if (!needle || (item.name + " " + item.node).toLowerCase().includes(needle)) {
          const el = document.createElement("div")
          el.id = "t" + visible.length
          visible.push(item)
          el.setAttribute("role", "treeitem")
          el.setAttribute("aria-level", String(item.level))
          el.style.paddingLeft = (needle ? 0 : Math.min(item.level - 1, 7) * 13) + "px"
          el.title = item.node ? item.name + " · " + item.node : t("NodeLimit")
          const expander = document.createElement("button")
          expander.className = "expand"
          expander.tabIndex = -1
          expander.disabled = !item.branch || !!pending
          expander.setAttribute("aria-label", t("ExpandCollapse"))
          if (item.branch) {
            expander.append(icon("arrow"))
            el.setAttribute("aria-expanded", String(!!item.open))
            expander.onclick = event => {
              event.stopPropagation()
              view.focus()
              choose(item)
              expand(item)
            }
          }
          const symbol = icon(item.kind === "branch" ? "branch" : "item")
          if (item.kind === "branch") symbol.classList.add("folder")
          const label = document.createElement("span")
          label.textContent = item.name || item.node || "—"
          el.append(expander, symbol, label)
          el.onclick = () => { view.focus(); choose(item) }
          el.ondblclick = event => {
            if (!event.target.closest(".expand")) add(item)
          }
          content.append(el)
        }
        if (item.open) visit(item)
      }
      if (parent.next != null && !needle) {
        const more = document.createElement("button")
        more.textContent = t("More")
        more.dataset.more = ""
        more.disabled = !!pending
        more.onclick = () => {
          // Loading replaces the button. Keep keyboard focus on the stable tree.
          view.focus({ preventScroll: true })
          enqueue(() => load(parent, parent.next))
        }
        content.append(more)
      }
    }
    visit(root)
    if (pending) content.append(t("Loading"))
    else if (!visible.length && root.loaded) content.append(t(needle ? "NoMatch" : "NoData"))
    view.replaceChildren(content)
    if (!visible.includes(active)) active = visible[0]
    $("add").disabled = true
    if (active) choose(active)
    else view.removeAttribute("aria-activedescendant")
  }

  view.onkeydown = event => {
    if (event.target !== view || !active || pending) return
    const index = visible.indexOf(active)
    switch (event.key) {
      case "ArrowDown": choose(visible[index + 1]); break
      case "ArrowUp": choose(visible[index - 1]); break
      case "Home": choose(visible[0]); break
      case "End": choose(visible.at(-1)); break
      case "ArrowRight":
        if (!active.open) expand(active)
        else if (visible[index + 1]?.parent === active) choose(visible[index + 1])
        break
      case "ArrowLeft":
        if (active.open) expand(active)
        else if (visible.includes(active.parent)) choose(active.parent)
        break
      case "Enter":
        if (!event.repeat) add(active)
        break
      default: return
    }
    event.preventDefault()
    $("t" + visible.indexOf(active))?.scrollIntoView({ block: "nearest" })
  }
  $("treeSearch").oninput = render
  $("treeSearch").onkeydown = event => {
    if (event.key === "ArrowDown") view.focus()
  }
  $("reload").onclick = () => enqueue(() => { reset(); return load(root) })
  $("add").onclick = () => add(active)
  reset()
  return { render, reset, loadRoot: () => load(root), needsRoot: () => !$("browser").hidden && !root.loaded }
}
