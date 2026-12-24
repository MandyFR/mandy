import type { ModKind } from '../../lib/backend/types'

/** One line drawing per kind, on a 20 x 20 grid (stroked, never filled). */
export const KIND_ICON: Record<ModKind, string> = {
  menu: 'M4 6h12M4 10h12M4 14h7',
  driving:
    'M10 3a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM10 8.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6zM3.2 9l5 .6M16.8 9l-5 .6M10 11.8V17',
  camera: 'M3 7h3l1.4-2h5.2L14 7h3v8.5H3zM10 8.6a2.6 2.6 0 1 0 0 5.2 2.6 2.6 0 0 0 0-5.2z',
  picture: 'M3 4.5h14v11H3zM3 13l4-3.8 3.6 3.2 2.4-2L17 13.5',
  sound: 'M7.5 14.5V5l8-1.6v9.4M7.5 14.5a2 2 0 1 1-4 0 2 2 0 0 1 4 0zM15.5 12.8a2 2 0 1 1-4 0 2 2 0 0 1 4 0z',
  world:
    'M10 17.2s5.2-4.6 5.2-9a5.2 5.2 0 1 0-10.4 0c0 4.4 5.2 9 5.2 9zM10 6.4a1.9 1.9 0 1 0 0 3.8 1.9 1.9 0 0 0 0-3.8z',
  comfort: 'M10 3.2l2.1 4.3 4.7.7-3.4 3.3.8 4.7-4.2-2.2-4.2 2.2.8-4.7-3.4-3.3 4.7-.7z',
  multiplayer:
    'M7 5a2.4 2.4 0 1 0 0 4.8A2.4 2.4 0 0 0 7 5zM2.8 15.5c.3-2.5 2-4 4.2-4s3.9 1.5 4.2 4M13.4 5.4a2.1 2.1 0 0 1 0 4M14 11.6c1.8.3 3 1.7 3.2 3.9',
}
