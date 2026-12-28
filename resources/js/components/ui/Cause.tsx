import Breakable from '@/components/ui/Breakable';
import { inShort } from '@/lib/cause';

/** Why a status is what it is, in two lines under it. The whole text is on hover; show it in the row's details too. */
export default function Cause({ children }: { children: string }) {
    return (
        <span className="line-clamp-2 max-w-md min-w-[26ch] text-xs text-fg-muted" title={children}>
            <Breakable>{inShort(children)}</Breakable>
        </span>
    );
}
