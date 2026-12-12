import type { Texture } from './api'

// Patrones geométricos de fondo, dibujados como SVG en línea (sin imágenes).
// Cada uno es una tesela que se repite; `ink` es el color del trazo.
const hex = (cx: number, cy: number, r: number) => {
  const pts = [-90, -30, 30, 90, 150, 210].map((a) => {
    const t = (a * Math.PI) / 180
    return `${(cx + r * Math.cos(t)).toFixed(2)},${(cy + r * Math.sin(t)).toFixed(2)}`
  })
  return `<polygon points="${pts.join(' ')}"/>`
}

const R = 16
const HW = Math.sqrt(3) * R // ancho de la tesela de hexágonos
const TH = (Math.sqrt(3) / 2) * 36 // alto de la tesela de triángulos

const TILES: Record<Exclude<Texture, 'none'>, { w: number; h: number; body: string }> = {
  hexagons: {
    w: HW, h: 3 * R,
    body: [[0, 0], [HW, 0], [HW / 2, 1.5 * R], [0, 3 * R], [HW, 3 * R]].map(([x, y]) => hex(x, y, R)).join(''),
  },
  circles: {
    w: 44, h: 44,
    body: [[0, 0], [44, 0], [0, 44], [44, 44], [22, 22]].map(([x, y]) => `<circle cx="${x}" cy="${y}" r="12"/>`).join(''),
  },
  waves: {
    w: 64, h: 22,
    body: '<path d="M0 11 Q16 3 32 11 T64 11"/>',
  },
  triangles: {
    w: 36, h: TH,
    body: `<path d="M0 0H36M0 ${TH}H36M0 ${TH}L18 0L36 ${TH}"/>`,
  },
  crosses: {
    w: 28, h: 28,
    body: '<path d="M14 9V19M9 14H19" stroke-linecap="round"/>',
  },
}

export const TEXTURES: Texture[] = ['none', 'hexagons', 'circles', 'waves', 'triangles', 'crosses']

/** `url(...)` con el patrón dibujado en el color y la opacidad dados, o `none`. */
export function textureUrl(t: Texture, ink: string, opacity: number): string {
  if (t === 'none' || !TILES[t]) return 'none'
  const { w, h, body } = TILES[t]
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w.toFixed(2)}" height="${h.toFixed(2)}">`
    + `<g fill="none" stroke="${ink}" stroke-opacity="${opacity}" stroke-width="1">${body}</g></svg>`
  return `url("data:image/svg+xml,${encodeURIComponent(svg)}")`
}

/** Fija en el documento las dos versiones del patrón: trazo oscuro (tema claro) y claro (tema oscuro). */
export function applyTexture(t: Texture, root: HTMLElement = document.documentElement) {
  root.style.setProperty('--texture-on-light', textureUrl(t, '#18202c', 0.09))
  root.style.setProperty('--texture-on-dark', textureUrl(t, '#e6e9ef', 0.08))
}
