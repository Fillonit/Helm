import { useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { FilePreview } from "../FilePreview";

// All markdown styling lives here as descendant utilities on one wrapper, so the
// rendered HTML stays token-styled (no raw colors) and consistent with the app.
const MD =
  "select-text text-[14px] leading-relaxed text-ink " +
  "[&>*:first-child]:mt-0 [&>*:last-child]:mb-0 " +
  "[&_p]:my-2 " +
  "[&_h1]:mb-1.5 [&_h1]:mt-4 [&_h1]:text-[18px] [&_h1]:font-semibold [&_h1]:tracking-[-0.01em] " +
  "[&_h2]:mb-1.5 [&_h2]:mt-4 [&_h2]:text-[15px] [&_h2]:font-semibold " +
  "[&_h3]:mb-1 [&_h3]:mt-3 [&_h3]:text-[13px] [&_h3]:font-semibold [&_h3]:text-ink-2 " +
  "[&_ul]:my-2 [&_ul]:list-disc [&_ul]:pl-5 " +
  "[&_ol]:my-2 [&_ol]:list-decimal [&_ol]:pl-5 " +
  "[&_li]:my-0.5 [&_li]:marker:text-ink-3 " +
  "[&_a]:text-accent [&_a]:underline [&_a]:underline-offset-2 " +
  "[&_strong]:font-semibold [&_strong]:text-ink " +
  "[&_em]:italic " +
  "[&_blockquote]:my-2 [&_blockquote]:border-l-2 [&_blockquote]:border-line [&_blockquote]:pl-3 [&_blockquote]:text-ink-2 " +
  "[&_hr]:my-4 [&_hr]:border-line-subtle " +
  // inline code chip
  "[&_code]:rounded-[5px] [&_code]:border [&_code]:border-line-subtle [&_code]:bg-panel [&_code]:px-1.5 [&_code]:py-px [&_code]:font-mono [&_code]:text-[12px] [&_code]:text-[color:var(--accent-hover)] " +
  // fenced code block: reset the chip styling on the inner <code>
  "[&_pre]:my-2 [&_pre]:overflow-x-auto [&_pre]:rounded-[var(--r)] [&_pre]:border [&_pre]:border-line-subtle [&_pre]:bg-panel [&_pre]:p-3 " +
  "[&_pre_code]:border-0 [&_pre_code]:bg-transparent [&_pre_code]:p-0 [&_pre_code]:text-[12px] [&_pre_code]:leading-[1.6] [&_pre_code]:text-ink-2 " +
  // tables (gfm)
  "[&_table]:my-2 [&_table]:block [&_table]:w-full [&_table]:overflow-x-auto [&_table]:border-collapse " +
  "[&_th]:border [&_th]:border-line-subtle [&_th]:px-2 [&_th]:py-1 [&_th]:text-left [&_th]:font-semibold " +
  "[&_td]:border [&_td]:border-line-subtle [&_td]:px-2 [&_td]:py-1";

/**
 * A file link is a relative path with no URL scheme (no `foo:` prefix) and no
 * `#` anchor — e.g. `README.md` or `src/foo.ts`. Those open the in-app
 * previewer; anything else (http/https/mailto/#anchor) stays a normal link.
 */
function isFileLink(href: string | undefined): href is string {
  return (
    href !== undefined &&
    href.length > 0 &&
    !/^[a-z][a-z0-9+.-]*:/i.test(href) &&
    !href.startsWith("#")
  );
}

/**
 * Render assistant message text as GitHub-flavoured markdown, styled through the
 * design tokens. Used for structured-agent chat (never PTY output, which xterm
 * renders raw). Links to workspace files (relative paths) open an in-app
 * preview overlay instead of navigating; external links open normally.
 */
export function Markdown({
  text,
  workspaceId,
}: {
  text: string;
  workspaceId: number;
}): JSX.Element {
  const [preview, setPreview] = useState<string | null>(null);
  return (
    <div className={MD}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          a({ href, children }) {
            if (isFileLink(href)) {
              return (
                <button
                  type="button"
                  className="text-accent underline underline-offset-2"
                  onClick={() => setPreview(href)}
                >
                  {children}
                </button>
              );
            }
            return (
              <a href={href} target="_blank" rel="noreferrer">
                {children}
              </a>
            );
          },
        }}
      >
        {text}
      </ReactMarkdown>
      {preview !== null ? (
        <FilePreview
          workspaceId={workspaceId}
          path={preview}
          onClose={() => setPreview(null)}
        />
      ) : null}
    </div>
  );
}
