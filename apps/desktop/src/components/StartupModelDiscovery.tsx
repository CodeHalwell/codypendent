export function StartupModelDiscovery({ pending, error, onRetry, emptyCatalog, onManageModels }: {
  pending: boolean; error: string | null; onRetry: () => void;
  emptyCatalog?: boolean; onManageModels?: () => void;
}) {
  if (!pending && !error && !emptyCatalog) return null;
  return <div style={{ padding: "0 24px", fontSize: 13 }}>
    {pending && <p role="status">Finding models and agents… Available models can be used now.</p>}
    {error && <p role="alert">{error}{" "}<button type="button" disabled={pending} onClick={onRetry}>Retry discovery</button></p>}
    {!pending && !error && emptyCatalog && <p role="alert">
      No models are configured yet, so messages cannot be sent until one is added.{" "}
      {onManageModels && <button type="button" onClick={onManageModels}>Open model settings</button>}
    </p>}
  </div>;
}
