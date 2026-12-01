import { invoke } from "@tauri-apps/api/core";

interface GatewayStatus {
  running: boolean;
}

interface PairingResponse {
  pairing_token: string;
  code: string | null;
  expires_at: string | null;
}

export const mobileControlApi = {
  status: () => invoke<GatewayStatus>("mobile_control_status"),
  start: () => invoke<GatewayStatus>("mobile_control_start"),
  stop: () => invoke<GatewayStatus>("mobile_control_stop"),
  pair: () => invoke<PairingResponse>("mobile_control_pair"),
};
