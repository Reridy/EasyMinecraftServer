import { invoke } from "@tauri-apps/api/core";

export interface Friendly {
  cause: string;
  fix: string;
}

export interface Player {
  name: string;
  pending: boolean;
}

export interface ServerView {
  id: string;
  name: string;
  summary: string;
  state: "stopped" | "starting" | "running" | "stopping";
  stateText: string;
  busy: boolean;
  error: Friendly | null;
  players: Player[];
  canForceStop: boolean;
  localAddress: string;
  publicAddress: string | null;
  inviteStep: string | null;
  backupStep: string | null;
  /** 백업 목록이 바뀔 때마다 커진다. */
  backups: number;
}

export interface Backup {
  file: string;
  size: number;
  time: number;
  name: string;
  reason: "manual" | "auto" | "beforeRestore";
  skipped: string[];
}

export interface Snapshot {
  servers: ServerView[];
  creating: { text: string; fraction: number | null } | null;
  update: { current: string; found: { version: string; notes: string } | null; progress: number | null };
}

export interface ConsolePage {
  first: number;
  next: number;
  lines: string[];
}

export interface PaperVersion {
  id: string;
  minimumJava: number;
}

export interface Settings {
  memoryMb: number;
  maxPlayers: number;
  port: number;
}

export interface CreateRequest {
  name: string;
  version: PaperVersion;
  memoryMb: number;
  maxPlayers: number;
  ownerNickname: string;
  eulaAccepted: boolean;
}

const forServer =
  <T = void>(command: string) =>
  (id: string) =>
    invoke<T>(command, { id });

export const api = {
  snapshot: () => invoke<Snapshot>("snapshot"),
  console: (id: string, from: number) => invoke<ConsolePage>("console", { id, from }),
  memoryInfo: () => invoke<{ totalGb: number | null; recommendedGb: number }>("memory_info"),
  versions: () => invoke<PaperVersion[]>("versions"),
  versionNote: (version: string) => invoke<string | null>("version_note", { version }),
  create: (request: CreateRequest) => invoke<string>("create", { request }),
  start: forServer("start"),
  stop: forServer("stop"),
  forceStop: forServer("force_stop"),
  duplicate: forServer("duplicate"),
  delete: (id: string, withBackups: boolean) => invoke<void>("delete", { id, withBackups }),
  backups: forServer<{ items: Backup[]; total: number }>("backups"),
  deleteBackup: (id: string, file: string) => invoke<void>("delete_backup", { id, file }),
  backUp: (id: string, name: string) => invoke<void>("back_up", { id, name }),
  online: forServer<number | null>("online"),
  restore: (id: string, file: string, everything: boolean, restart: boolean) =>
    invoke<void>("restore", { id, file, everything, restart }),
  openBackups: forServer("open_backups"),
  openRisks: forServer<string[]>("open_risks"),
  invite: forServer("invite"),
  cancelInvite: forServer("cancel_invite"),
  openFolder: forServer("open_folder"),
  settings: forServer<Settings>("settings"),
  sendCommand: (id: string, command: string) => invoke<void>("send_command", { id, command }),
  rename: (id: string, name: string) => invoke<void>("rename", { id, name }),
  applySettings: (id: string, settings: Settings) => invoke<void>("apply_settings", { id, settings }),
  addPlayer: (id: string, name: string) => invoke<void>("add_player", { id, name }),
  removePlayer: (id: string, name: string) => invoke<void>("remove_player", { id, name }),
  openEula: () => invoke<void>("open_eula"),
  checkUpdate: () => invoke<boolean>("check_update"),
  installUpdate: () => invoke<void>("install_update"),
};

/** 명령이 던진 것을 화면에 보일 오류로 바꾼다. */
export function asFriendly(error: unknown): Friendly {
  if (typeof error === "object" && error && "cause" in error && "fix" in error) return error as Friendly;
  return {
    cause: `예상하지 못한 오류가 났습니다: ${String(error)}`,
    fix: "다시 시도해도 같다면 이 문구를 개발자에게 알려 주세요.",
  };
}
