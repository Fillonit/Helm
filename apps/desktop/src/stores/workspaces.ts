import { create } from "zustand";
import type {
  CreateProjectInput,
  DiffStat,
  FileChange,
  Project,
  Workspace,
} from "../lib/protocol";
import { diffTotals } from "../lib/changes";
import {
  archiveWorkspace,
  createProject,
  createWorkspace,
  listProjects,
  listWorkspaces,
  workspaceChangedFiles,
} from "../lib/client";

const PANEL_COLLAPSED_KEY = "helm.changesPanelCollapsed";

function readCollapsed(): boolean {
  if (typeof localStorage === "undefined") return false;
  return localStorage.getItem(PANEL_COLLAPSED_KEY) === "1";
}

function persistCollapsed(collapsed: boolean): void {
  if (typeof localStorage === "undefined") return;
  localStorage.setItem(PANEL_COLLAPSED_KEY, collapsed ? "1" : "0");
}

interface WorkspacesStore {
  projects: Project[];
  workspacesByProject: Record<number, Workspace[]>;
  diffStats: Record<number, DiffStat>;
  changedFiles: Record<number, FileChange[]>;
  selectedWorkspaceId: number | null;
  changesPanelCollapsed: boolean;
  loadProjects: () => Promise<void>;
  loadWorkspaces: (projectId: number) => Promise<void>;
  addProject: (input: CreateProjectInput) => Promise<Project>;
  addWorkspace: (projectId: number, name: string) => Promise<Workspace>;
  archive: (workspaceId: number) => Promise<void>;
  select: (workspaceId: number) => void;
  refreshChangedFiles: (workspaceId: number) => Promise<void>;
  toggleChangesPanel: () => void;
}

export const useWorkspaces = create<WorkspacesStore>((set, get) => ({
  projects: [],
  workspacesByProject: {},
  diffStats: {},
  changedFiles: {},
  selectedWorkspaceId: null,
  changesPanelCollapsed: readCollapsed(),
  loadProjects: async (): Promise<void> => {
    const projects = await listProjects();
    set({ projects });
    await Promise.all(projects.map((p) => get().loadWorkspaces(p.id)));
  },
  loadWorkspaces: async (projectId): Promise<void> => {
    const workspaces = await listWorkspaces(projectId);
    set((prev) => ({
      workspacesByProject: {
        ...prev.workspacesByProject,
        [projectId]: workspaces,
      },
    }));
  },
  addProject: async (input): Promise<Project> => {
    const project = await createProject(input);
    set((prev) => ({ projects: [...prev.projects, project] }));
    return project;
  },
  addWorkspace: async (projectId, name): Promise<Workspace> => {
    const workspace = await createWorkspace(projectId, name);
    set((prev) => ({
      workspacesByProject: {
        ...prev.workspacesByProject,
        [projectId]: [
          ...(prev.workspacesByProject[projectId] ?? []),
          workspace,
        ],
      },
    }));
    get().select(workspace.id);
    return workspace;
  },
  archive: async (workspaceId): Promise<void> => {
    await archiveWorkspace(workspaceId);
    set((prev) => {
      const workspacesByProject: Record<number, Workspace[]> = {};
      for (const [pid, list] of Object.entries(prev.workspacesByProject)) {
        workspacesByProject[Number(pid)] = list.map((w) =>
          w.id === workspaceId ? { ...w, status: "archived" } : w,
        );
      }
      return {
        workspacesByProject,
        selectedWorkspaceId:
          prev.selectedWorkspaceId === workspaceId
            ? null
            : prev.selectedWorkspaceId,
      };
    });
  },
  select: (workspaceId): void => {
    set({ selectedWorkspaceId: workspaceId });
    void get().refreshChangedFiles(workspaceId);
  },
  // One fetch, two renders: the per-file changes feed both the Changes panel
  // (rows + total badge) and the sidebar diff-stat pill (summed totals).
  refreshChangedFiles: async (workspaceId): Promise<void> => {
    const files = await workspaceChangedFiles(workspaceId);
    set((prev) => ({
      changedFiles: { ...prev.changedFiles, [workspaceId]: files },
      diffStats: { ...prev.diffStats, [workspaceId]: diffTotals(files) },
    }));
  },
  toggleChangesPanel: (): void => {
    set((prev) => {
      const collapsed = !prev.changesPanelCollapsed;
      persistCollapsed(collapsed);
      return { changesPanelCollapsed: collapsed };
    });
  },
}));
