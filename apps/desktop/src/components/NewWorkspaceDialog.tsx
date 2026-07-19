import { useEffect, useId, useState, type FormEvent } from "react";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";
import { Dialog, TextField } from "./ui/Dialog";
import { ModelPicker, loadAgentOptions } from "./ModelPicker";
import { useWorkspaces } from "../stores/workspaces";
import { useSessions } from "../stores/sessions";
import { projectBranches, sendToSession, startSession } from "../lib/client";

const AGENTS = ["claude", "codex"] as const;

/**
 * Slug for the auto-suggested branch segment: lowercase alphanumerics with other
 * runs collapsed to single dashes and trimmed. Only used to prefill the (fully
 * editable) branch field from the workspace name — git validates the final value.
 */
function slugify(name: string): string {
  const slug = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return slug;
}

function branchFor(name: string): string {
  const slug = slugify(name);
  return slug ? `helm/${slug}` : "";
}

/**
 * Rich workspace creation (Superset-style): name, branch, base-branch picker,
 * an initial prompt, and agent/model/effort pickers. On submit the workspace is
 * created on the chosen branch off the chosen base and selected; if a prompt is
 * given the chosen agent is started and the prompt sent (auto-start).
 */
export function NewWorkspaceDialog({
  projectId,
  onClose,
}: {
  projectId: number;
  onClose: () => void;
}): JSX.Element {
  const addWorkspace = useWorkspaces((s) => s.addWorkspace);
  const project = useWorkspaces((s) =>
    s.projects.find((p) => p.id === projectId),
  );

  const [name, setName] = useState("");
  const [branch, setBranch] = useState("");
  const [branchEdited, setBranchEdited] = useState(false);
  const [branches, setBranches] = useState<string[]>([]);
  const [baseBranch, setBaseBranch] = useState("");
  const [prompt, setPrompt] = useState("");
  const [agent, setAgent] = useState<string>(AGENTS[0]);
  const [model, setModel] = useState<string | null>(null);
  const [effort, setEffort] = useState<string | null>(null);

  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [branchError, setBranchError] = useState<string | undefined>(undefined);

  const baseId = useId();
  const promptId = useId();

  // Populate the base-branch picker on mount; default to the project's base
  // branch when the repo still has it, else the first listed branch.
  useEffect(() => {
    let cancelled = false;
    void projectBranches(projectId)
      .then((list) => {
        if (cancelled) return;
        setBranches(list);
        const preferred =
          project && list.includes(project.base_branch)
            ? project.base_branch
            : (list[0] ?? "");
        setBaseBranch(preferred);
      })
      .catch(() => {
        // Leave the picker empty on failure; submit validation surfaces it.
      });
    return () => {
      cancelled = true;
    };
  }, [projectId, project]);

  // Seed the model/effort picker from the selected agent's defaults, matching
  // WorkspaceView's StartBlock so it opens on sensible values.
  useEffect(() => {
    let cancelled = false;
    void loadAgentOptions(agent)
      .then((opts) => {
        if (cancelled) return;
        setModel(opts.default_model);
        setEffort(opts.default_effort);
      })
      .catch(() => {
        // Swallow: loadAgentOptions evicts its cache on failure and re-seeds on
        // the next mount; defaults stay unseeded meanwhile.
      });
    return () => {
      cancelled = true;
    };
  }, [agent]);

  const onNameChange = (next: string): void => {
    setName(next);
    // Keep the branch synced to the slugged name until the user edits it.
    if (!branchEdited) setBranch(branchFor(next));
  };

  const submit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    const trimmedBranch = branch.trim();
    if (trimmedBranch === "") {
      setBranchError("Required");
      return;
    }
    if (baseBranch.trim() === "") {
      setError("Pick a base branch");
      return;
    }
    setBranchError(undefined);
    setError(null);
    setSubmitting(true);

    // Create the workspace first. On failure the workspace does NOT exist, so
    // keeping the dialog open for a retry is safe.
    let workspace;
    try {
      workspace = await addWorkspace(projectId, {
        name: name.trim() || undefined,
        branch: trimmedBranch,
        base_branch: baseBranch,
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setSubmitting(false);
      return;
    }

    // The workspace (worktree + branch) now exists and is selected, so the
    // dialog's job is done — close it. Starting the agent with the prompt is
    // best-effort: if it fails the user just starts it from the workspace view,
    // and re-submitting here (which would recreate the branch) is prevented.
    onClose();
    const trimmedPrompt = prompt.trim();
    if (trimmedPrompt !== "") {
      try {
        const session = await startSession(workspace.id, agent, model, effort);
        const store = useSessions.getState();
        store.setSessions([session]);
        store.activateSession(workspace.id, session.id);
        await sendToSession(session.id, trimmedPrompt);
      } catch {
        // Workspace exists; the user can start the agent from its start block.
      }
    }
  };

  return (
    <Dialog title="New workspace" onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-3">
        <TextField
          label="Workspace name"
          placeholder="optional"
          value={name}
          onChange={(e) => onNameChange(e.target.value)}
        />
        <TextField
          label="Branch name"
          placeholder="helm/fix-login-bug"
          value={branch}
          error={branchError}
          onChange={(e) => {
            setBranchEdited(true);
            setBranch(e.target.value);
          }}
        />
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor={baseId}
            className="text-[11px] font-medium text-ink-2"
          >
            Base branch
          </label>
          <select
            id={baseId}
            value={baseBranch}
            onChange={(e) => setBaseBranch(e.target.value)}
            className="h-8 select-text rounded-[var(--r)] border border-line bg-panel px-2.5 text-[13px] text-ink shadow-[inset_0_1px_0_var(--hl)] transition-colors focus:border-accent"
          >
            {branches.length === 0 ? (
              <option value="">No branches</option>
            ) : (
              branches.map((b) => (
                <option key={b} value={b}>
                  {b}
                </option>
              ))
            )}
          </select>
        </div>
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor={promptId}
            className="text-[11px] font-medium text-ink-2"
          >
            What do you want to do?
          </label>
          <textarea
            id={promptId}
            rows={3}
            placeholder="optional — describe the task to kick off the agent"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            className="select-text resize-none rounded-[var(--r)] border border-line bg-panel px-2.5 py-2 text-[13px] text-ink shadow-[inset_0_1px_0_var(--hl)] transition-colors placeholder:text-ink-3 focus:border-accent"
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <span className="text-[11px] font-medium text-ink-2">Agent</span>
          <div
            role="radiogroup"
            aria-label="Agent"
            className="inline-flex self-start rounded-md border border-line bg-surface p-0.5"
          >
            {AGENTS.map((a) => {
              const selected = a === agent;
              return (
                <button
                  key={a}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  onClick={() => setAgent(a)}
                  className={`h-7 rounded-[5px] px-3 font-mono text-[12px] transition-colors ${
                    selected
                      ? "bg-raised text-ink shadow-[inset_0_0_0_1px_var(--border)]"
                      : "text-ink-3 hover:text-ink-2"
                  }`}
                >
                  {a}
                </button>
              );
            })}
          </div>
        </div>
        <ModelPicker
          agent={agent}
          model={model}
          effort={effort}
          onChange={(nextModel, nextEffort) => {
            setModel(nextModel);
            setEffort(nextEffort);
          }}
          disabled={submitting}
        />
        {error ? (
          <p className="text-[12px] text-[var(--status-error)]">{error}</p>
        ) : null}
        <div className="mt-1 flex items-center justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={submitting}>
            {submitting ? <Spinner size={14} /> : null}
            Create
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
