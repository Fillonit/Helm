/**
 * True when any dismissible overlay is currently mounted — a modal dialog
 * (`[role="dialog"]`) or a popover menu (`[role="menu"]`). Global key handlers
 * (e.g. the composer's Escape-to-interrupt) defer to overlays so a single
 * Escape dismisses the overlay instead of firing the background action. Any new
 * overlay inherits this rule for free by using the correct ARIA role.
 */
export function overlayOpen(): boolean {
  return document.querySelector('[role="dialog"], [role="menu"]') !== null;
}
