const inks = ["var(--cody-link)", "var(--cody-success-text)", "var(--cody-warning-text)", "var(--cody-accent)"];

function Edge({ mark, column, first, last }: { mark: string; column: number; first: boolean; last: boolean }) {
  const x = 10 + column * 10;
  const colour = inks[Math.floor(column / 2) % inks.length];
  if (mark === "*") return <g stroke={colour} strokeWidth={2}>
    <path d={"M" + x + " " + (first ? 13 : 0) + " V" + (last ? 13 : 26)} />
    <circle cx={x} cy={13} r={4} fill="var(--cody-canvas)" />
  </g>;
  const paths: Record<string, string> = {
    "|": "M0 0V26", "/": "M10 0L-10 26", "\\": "M-10 0L10 26",
    "-": "M-10 13H10", ".": "M-10 13H0V26", "_": "M-10 26H10",
  };
  return paths[mark] ? <path d={paths[mark]} transform={"translate(" + x + " 0)"} stroke={colour} strokeWidth={2} fill="none" /> : null;
}

const splitRow = /^([*|. /\\_-]+)(?:([a-f0-9]{4,64})\s+(?:\(([^)]*)\) )?(.*))?$/;

function Row({ line, first, last }: { line: string; first: boolean; last: boolean }) {
  const parsed = splitRow.exec(line);
  if (!parsed || parsed[1].length > 128) return <div>{line}</div>;
  const [, tracks, commit, ref, subject] = parsed;
  const [message, author] = (subject || "").split(/  · (?=[^·]*$)/);
  return <div className="branch-commit">
    <svg width={tracks.length * 10 + 8} height={26} aria-hidden="true">
      {[...tracks].map((mark, column) => <Edge key={column} mark={mark} column={column} first={first} last={last} />)}
    </svg>
    {commit && <code>{commit}</code>}
    {ref && <bdi>{ref}</bdi>}
    {message && <span>{message}</span>}
    {author && <small>{author}</small>}
  </div>;
}

export function CommitGraph({ graph }: { graph: string }) {
  const rows = graph.trimEnd().split("\n");
  return <div tabIndex={0} role="region" aria-label="Commit graph" className="branch-graph">
    {rows.map((line, i) => <Row key={i} line={line} first={i === 0} last={i === rows.length - 1} />)}
  </div>;
}
