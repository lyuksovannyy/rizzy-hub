import Skeleton from '@/components/ui/Skeleton';
import AppLayout from '@/layouts/AppLayout';

/**
 * Stands in for a page asked for while full access is locked. The page's own handler never ran,
 * so this is a generic placeholder; the layout opens the unlock dialog over it.
 */
export default function Locked() {
    return (
        <AppLayout title="Locked">
            <div aria-hidden className="space-y-6">
                <div className="flex items-center gap-3">
                    <Skeleton className="size-11 shrink-0 rounded-xl" />
                    <Skeleton className="h-8 w-48" />
                    <Skeleton className="ml-auto h-9 w-28 rounded-full" />
                </div>
                <Skeleton className="h-4 w-80 max-w-full" />
                <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                    {[0, 1, 2].map((card) => (
                        <div key={card} className="card space-y-3">
                            <Skeleton className="h-5 w-32" />
                            <Skeleton className="h-4 w-full" />
                            <Skeleton className="h-4 w-2/3" />
                        </div>
                    ))}
                </div>
                <div className="card space-y-3">
                    {[0, 1, 2, 3].map((row) => (
                        <div key={row} className="flex items-center gap-3">
                            <Skeleton className="size-8 shrink-0 rounded-full" />
                            <Skeleton className="h-4 flex-1" />
                            <Skeleton className="h-4 w-16 max-sm:hidden" />
                        </div>
                    ))}
                </div>
            </div>
        </AppLayout>
    );
}
