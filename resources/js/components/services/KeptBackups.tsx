import { Checkbox } from '@/components/ui/base/checkbox';
import type { BackupPlan } from '@/types/backups';

/** What becomes of a service's backups when it is removed, with the choice to delete them too. For a removal's form. */
export default function KeptBackups({ stored: { count, on } }: { stored: BackupPlan['stored'] }) {
    if (count === 0) return null;
    const places = new Intl.ListFormat('en-GB').format(on);

    return (
        <div className="space-y-2 border-t border-line pt-3">
            <p className="text-sm wrap-anywhere text-fg-muted">
                {count === 1
                    ? `Its backup stays on ${places}, but the hub forgets it and can't restore it any more.`
                    : `Its ${count} backups stay on ${places}, but the hub forgets them and can't restore them any more.`}
            </p>
            <label className="flex items-center gap-2 text-sm">
                <Checkbox name="backups" value="1" /> Also delete its backups
            </label>
        </div>
    );
}
