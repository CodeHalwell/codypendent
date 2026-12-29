import { useContext } from "react";
import { ActivityPreference } from "./SessionActions.js";
import type { ReactNode } from "react";
import type { TranscriptItem } from "../types.js";
import { ToolActivity } from "./ToolActivity.js";

export function WorkActivity({ items, renderItem }: { items: TranscriptItem[]; renderItem: (item: TranscriptItem) => ReactNode }) {
  const level=useContext(ActivityPreference);
  const progress = items.filter((item) => item.type === "thought");
  const actions = items.filter((item) => item.type !== "thought");
  return <div className="transcript-work-phase">
    {level!=="Quiet" && progress.length > 0 && <div className="transcript-work-progress">{progress.map(renderItem)}</div>}
    {actions.length > 0 && <ToolActivity key={level} expanded={level==="Detailed"} items={actions} renderItem={renderItem} />}
  </div>;
}
