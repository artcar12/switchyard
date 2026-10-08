// The bar is the drag strip: with Overlay on (macOS) the panel has no native title bar, so the
// page moves the window ("deep": anywhere in the bar except its buttons and links).
export function Panel() {
  return (
    <div class="pn-shell">
      <header class="pn-bar" data-tauri-drag-region="deep">
        <h1 class="pn-title">Switchyard</h1>
      </header>
      <main class="pn-tiles" aria-label="Live sessions" />
    </div>
  );
}
