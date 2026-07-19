import { create } from "zustand";

export type DaemonStatus = "up" | "down" | "connecting";

interface DaemonStore {
  status: DaemonStatus;
  version: string | null;
  setStatus: (status: DaemonStatus) => void;
  setVersion: (version: string) => void;
}

export const useDaemon = create<DaemonStore>((set) => ({
  status: "connecting",
  version: null,
  setStatus: (status): void => set({ status }),
  setVersion: (version): void => set({ version }),
}));
