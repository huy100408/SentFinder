// Keep codes opaque, preserving the case-sensitive sf2 body. Native code checks the checksum.
export function inviteFromQr(raw: string): string | null {
  const code = raw.trim();
  return /^(?:sf2-[a-z0-9_.-]{60}|sf1:[a-z2-7]{1,8192}|sf-\d{4})$/i.test(code) ? code : null;
}

/** Scan a camera still locally. No photo or code leaves this view until the user joins. */
export async function decodeInvitePhoto(file: File): Promise<string | null> {
  const objectUrl = URL.createObjectURL(file);
  try {
    const image = new Image();
    image.src = objectUrl;
    const [{ default: jsQR }] = await Promise.all([import("jsqr"), image.decode()]);
    const scale = Math.min(1, 1600 / Math.max(image.naturalWidth, image.naturalHeight));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) throw new Error("Could not read the camera image");
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height);
    const qr = jsQR(pixels.data, pixels.width, pixels.height);
    return qr ? inviteFromQr(qr.data) : null;
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}
