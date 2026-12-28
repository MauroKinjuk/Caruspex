// The vehicle pack and seed chosen for the demo car, for this session only.
export const demoPackChoice: { pack: string; seed: string } = { pack: "", seed: "" };

// What open_demo gets for the chosen pack and seed. The demo truck and the
// built-in demo car take no pack, and a seed goes only with a pack, so a
// seed typed for a pack cannot stop the built-in demo car.
export function demoPackArgs(truck: boolean): { pack?: string; seed?: string } {
  if (truck || demoPackChoice.pack === "") return {};
  return { pack: demoPackChoice.pack, seed: demoPackChoice.seed || undefined };
}
