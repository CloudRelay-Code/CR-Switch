export function renderEnhancements(
  host: HTMLElement,
  request: (payload: Record<string, unknown>) => Promise<unknown>,
  options?: {deviceSettings?: boolean; trustedActions?: boolean; changed?: (key: string) => void},
): { ready: Promise<void>; dispose(): void; refresh(): Promise<void> };
