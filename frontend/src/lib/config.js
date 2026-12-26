export const API_BASE = (import.meta.env.PUBLIC_API_BASE ?? '').replace(/\/+$/, '');

export function apiUrl(path) {
  return `${API_BASE}${path}`;
}

export const RENDER_DEFAULTS = {
  fps: 60,
  width: 1366,
  height: 768,
  scrollSpeed: 25
};
