/**
 * ARIA tabs keyboard pattern (automatic activation): ArrowRight/Down moves
 * to the next tab, ArrowLeft/Up to the previous, Home/End to the first/last,
 * wrapping around. Returns the next index, or -1 when the key is not a tab
 * navigation key. Callers combine this with roving tabindex (selected tab
 * keeps tabindex 0, the rest -1) and move focus to the newly selected tab.
 */
export function nextTabIndex(key: string, current: number, count: number): number {
  if (count <= 0) return -1;
  switch (key) {
    case "ArrowRight":
    case "ArrowDown":
      return (current + 1) % count;
    case "ArrowLeft":
    case "ArrowUp":
      return (current - 1 + count) % count;
    case "Home":
      return 0;
    case "End":
      return count - 1;
    default:
      return -1;
  }
}
