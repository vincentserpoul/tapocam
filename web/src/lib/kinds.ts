const KINDS: Record<string, [string, string]> = {
  person: ["🧍", "Person"],
  pet: ["🐾", "Pet"],
  vehicle: ["🚗", "Vehicle"],
  motion: ["👀", "Motion"],
  tamper: ["⚠️", "Tampering"],
  linecross: ["📐", "Line crossed"],
  babycry: ["👶", "Baby crying"],
  bark: ["🐕", "Barking"],
  meow: ["🐈", "Meowing"],
  glass: ["🚨", "Glass breaking"],
  smart: ["🔔", "Smart event"],
};

export const kindLabel = (k: string) => {
  const [icon, text] = KINDS[k] ?? ["🔔", k];
  return { icon, text };
};
