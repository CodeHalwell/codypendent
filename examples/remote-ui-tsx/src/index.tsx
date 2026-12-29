import {
  Badge,
  Box,
  Button,
  Row,
  Stack,
  Text,
} from "@codypendent/ui";
import { createPureUiSurface, defaultWorkerCapabilities, runStdioUiWorker } from "@codypendent/ui/worker";

export interface AgentCardProps {
  agent: { id: string; name: string; status: "idle" | "running" | "failed" };
}

export function AgentCard({ agent }: AgentCardProps) {
  const tone =
    agent.status === "running"
      ? "positive"
      : agent.status === "failed"
      ? "critical"
      : "muted";

  return (
    <Box id={`agent:${agent.id}`} title={agent.name} border="rounded">
      <Row gap={1}>
        <Text weight="bold">Status:</Text>
        <Badge tone={tone}>{agent.status}</Badge>
      </Row>
      <Button id="open-agent" localEvents={["press"]} payload={{ agentId: agent.id }}>
        Open
      </Button>
    </Box>
  );
}

export interface PullRequestPanelProps {
  pr: { number: number; title: string; branch: string; reviewsApproved: boolean };
}

export function PullRequestPanel({ pr }: PullRequestPanelProps) {
  return (
    <Stack gap={1} border="single" title={`PR #${pr.number}`}>
      <Text role="heading" value={pr.title} />
      <Row gap={2}>
        <Text>Branch: {pr.branch}</Text>
        <Badge tone={pr.reviewsApproved ? "positive" : "warning"}>
          {pr.reviewsApproved ? "Approved" : "Review Required"}
        </Badge>
      </Row>
      <Row gap={1}>
        <Button id="merge-pr" localEvents={["press"]} payload={{ prNumber: pr.number }}>
          Merge
        </Button>
        <Button id="close-pr" localEvents={["press"]} payload={{ prNumber: pr.number }}>
          Close
        </Button>
      </Row>
    </Stack>
  );
}

export function MainView() {
  return (
    <Stack gap={2}>
      <AgentCard
        agent={{ id: "agent-1", name: "Code Reviewer", status: "running" }}
      />
      <PullRequestPanel
        pr={{
          number: 142,
          title: "Implement UI Polish Suite",
          branch: "feature/ui-polish",
          reviewsApproved: true,
        }}
      />
    </Stack>
  );
}

export const worker = createPureUiSurface({
  documentId: "main",
  render: () => <MainView />,
  onEvent(event) {
    if (event.type !== "press") return false;
    // stdout carries the worker protocol. Send example diagnostics to stderr.
    switch (event.targetId) {
      case "open-agent": console.error("Opening agent", event.payload); break;
      case "merge-pr": console.error("Merging PR", event.payload); break;
      case "close-pr": console.error("Closing PR", event.payload); break;
      default: return false;
    }
    return true;
  },
});

await runStdioUiWorker({
  pluginId: "example-remote-ui-tsx",
  capabilityOffer: defaultWorkerCapabilities({ capabilities: [], contributionPoints: ["panel"] }),
  surfaces: [worker],
  contributions: [{ id: "example-agent-card", point: "panel", renderer: "MainView", documentId: "main" }],
});
