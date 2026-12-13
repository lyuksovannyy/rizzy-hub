const colors: Record<string, string> = {
    running: 'bg-success',
    succeeded: 'bg-success',
    deploying: 'bg-info animate-pulse',
    queued: 'bg-info animate-pulse',
    removing: 'bg-info animate-pulse',
    adopted: 'bg-success',
    stopped: 'bg-fg-subtle',
    failed: 'bg-danger',
};

export default function StatusDot({ status }: { status: string }) {
    return <span className={`inline-block h-2 w-2 shrink-0 rounded-full ${colors[status] ?? 'bg-warning'}`} />;
}
