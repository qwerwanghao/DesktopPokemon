import { Vector3 } from "three";
export const angles: Record<string, [number, number]> = {
  正面: [0, 0],
  前左: [45, 0],
  左侧: [90, 0],
  背面: [180, 0],
  右侧: [-90, 0],
  前右: [-45, 0],
  俯视: [0, 65],
  仰视: [0, -60],
};
export function offset([yaw, pitch]: number[], distance: number) {
  return new Vector3().setFromSphericalCoords(distance, Math.PI * (0.5 - pitch / 180), (Math.PI * yaw) / 180);
}
