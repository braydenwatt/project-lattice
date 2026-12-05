import type { Group, IUniform, Object3D, Texture, Vector2 } from 'three'

export interface BlueTile {
  x: number
  z: number
  model: Object3D
}

export interface BlueTiles {
  sceneParent: Group
  centerTile: Vector2
  tileMap: { texture: Texture }
  tiles: Map<number, BlueTile>
  tileLoader: {
    load(x: number, z: number, cancelled: () => boolean, force?: boolean): Promise<Object3D>
  }
}

export class Map {
  constructor(id: string, root: string, liveRoot: string, loadBlocker: () => Promise<void>, events: EventTarget, compressed: boolean)
  data: {
    hires: { tileSize: { x: number; z: number }; translate: { x: number; z: number } }
    lowres: { lodCount: number }
  }
  animations: Array<{ step(delta: number): void }>
  loadedTextures: Texture[]
  hiresTileManager: BlueTiles
  lowresTileManager: BlueTiles[]
  load(hiresVertex: string, hiresFragment: string, lowresVertex: string, lowresFragment: string, uniforms: Record<string, IUniform>): Promise<void>
  loadMapArea(x: number, z: number, hires: number, lowres: number): void
  dispose(): void
}
