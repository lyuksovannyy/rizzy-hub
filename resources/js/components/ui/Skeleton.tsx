import { cn } from '@/lib/utils';

/** A placeholder block for content that isn't there yet. */
export default function Skeleton({ className }: { className?: string }) {
    return <div className={cn('rounded-lg bg-surface-2 motion-safe:animate-pulse', className)} />;
}
