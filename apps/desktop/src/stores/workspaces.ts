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
  deleteProject,
  listProjects,
  listWorkspaces,
  updateProject,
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
  editProject: (
    projectId: number,
    input: { name: string; base_branch: string; setup_script?: string },
  ) => Promise<void>;
  removeProject: (projectId: number) => Promise<void>;
  addWorkspace: (
    projectId: number,
    input: { name?: string; branch: string; base_branch: string },
  ) => Promise<Workspace>;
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
  editProject: async (projectId, input): Promise<void> => {
    const updated = await updateProject(projectId, input);
    set((prev) => ({
      projects: prev.projects.map((p) => (p.id === projectId ? updated : p)),
    }));
  },
  removeProject: async (projectId): Promise<void> => {
    await deleteProject(projectId);
    set((prev) => {
      const removed = prev.workspacesByProject[projectId] ?? [];
      const workspacesByProject = { ...prev.workspacesByProject };
      delete workspacesByProject[projectId];
      const selectedGone = removed.some(
        (w) => w.id === prev.selectedWorkspaceId,
      );
      return {
        projects: prev.projects.filter((p) => p.id !== projectId),
        workspacesByProject,
        selectedWorkspaceId: selectedGone ? null : prev.selectedWorkspaceId,
      };
    });
  },
  addWorkspace: async (projectId, input): Promise<Workspace> => {
    const workspace = await createWorkspace(projectId, input);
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
