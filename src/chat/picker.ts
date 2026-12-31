// One pill button opening one menu — the shared pattern for the header
// selectors (approval mode, conversation). The toggle, outside-click and
// Escape behaviour live here so the two pickers can't drift apart again.
export function createPicker(
  container: HTMLElement,
  button: HTMLButtonElement,
  menu: HTMLElement,
  onOpenChange?: (open: boolean) => void,
) {
  let open = false;
  function setOpen(next: boolean) {
    if (open === next) return;
    open = next;
    menu.hidden = !next;
    button.setAttribute("aria-expanded", String(next));
    onOpenChange?.(next);
  }
  button.addEventListener("click", (event) => {
    if (!event.isTrusted || button.disabled) return;
    setOpen(!open);
  });
  document.addEventListener("click", (event) => {
    // A click can replace its own row before reaching this listener.
    if (open && !event.composedPath().includes(container)) setOpen(false);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && open) setOpen(false);
  });
  return { isOpen: () => open, setOpen };
}
