const colors: Record<string, string> = {
    running: 'bg-emerald-500',
    succeeded: 'bg-emerald-500',
    deploying: 'bg-sky-500 animate-pulse',
    queued: 'bg-sky-500 animate-pulse',
    removing: 'bg-sky-500 animate-pulse',
    adopted: 'bg-emerald-500',
    stopped: 'bg-zinc-500',
    failed: 'bg-red-500',
};

export default function StatusDot({ status }: { status: string }) {
    return <span className={`inline-block h-2 w-2 shrink-0 rounded-full ${colors[status] ?? 'bg-amber-500'}`} />;
}
