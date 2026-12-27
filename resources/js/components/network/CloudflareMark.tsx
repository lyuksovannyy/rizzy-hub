import type { CloudflareState } from '@/components/network/hostnames';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/base/tooltip';
import { cn } from '@/lib/utils';

/** What the cloud is for. */
export const CLOUDFLARE_HELP =
    'Cloudflare answers for this name and hides your server’s address. Set SSL to Full (strict) at Cloudflare.';

/**
 * Whether a name goes through Cloudflare: an orange cloud when it does, a grey one when it doesn't,
 * a disabled one when it can't. It stands right after the host name; where Cloudflare has nothing to
 * do with the name (`state` is null) there is no cloud.
 */
export default function CloudflareMark({
    state,
    checked,
    onChange,
    describedBy,
}: {
    state: CloudflareState;
    checked: boolean;
    onChange: (checked: boolean) => void;
    /** The line that says in words why it can't be pressed. */
    describedBy?: string;
}) {
    if (!state) return null;
    const blocked = state.state === 'blocked';

    return (
        <>
            {checked && <input type="hidden" name="proxied" value="1" />}
            <Tooltip>
                <TooltipTrigger
                    render={
                        <button
                            type="button"
                            aria-label="Proxy through Cloudflare"
                            aria-pressed={checked}
                            aria-disabled={blocked || undefined}
                            aria-describedby={describedBy}
                            className={cn(
                                'tap size-9 shrink-0 justify-center rounded-[calc(var(--radius)*1.25)] ring-1 ring-control-edge ring-inset',
                                checked ? 'text-(--cloudflare)' : 'text-fg-subtle',
                                blocked ? 'cursor-not-allowed opacity-50' : 'hover:bg-hover',
                            )}
                            onClick={() => !blocked && onChange(!checked)}
                        />
                    }
                    // Pressing it changes what it says, so it stays to be read.
                    closeOnClick={false}
                >
                    <Cloud />
                </TooltipTrigger>
                <TooltipContent>
                    {blocked && <p>{state.reason}</p>}
                    <p className={cn(blocked && 'mt-1 text-fg-muted')}>{CLOUDFLARE_HELP}</p>
                </TooltipContent>
            </Tooltip>
        </>
    );
}

/** Cloudflare's own cloud in one colour. */
function Cloud() {
    return (
        <svg aria-hidden viewBox="0 0 256 116" className="w-6" fill="currentColor">
            <path d="M176.332 108.348c1.593-5.31 1.062-10.622-1.593-13.809-2.656-3.187-6.374-5.31-11.154-5.842L71.17 87.634c-.531 0-1.062-.53-1.593-.53-.531-.532-.531-1.063 0-1.594.531-1.062 1.062-1.594 2.124-1.594l92.946-1.062c11.154-.53 22.839-9.56 27.087-20.182l5.312-13.809c0-.532.531-1.063 0-1.594C191.203 20.182 166.772 0 138.091 0 111.535 0 88.697 16.995 80.73 40.896c-5.311-3.718-11.684-5.843-19.12-5.31-12.747 1.061-22.838 11.683-24.432 24.43-.531 3.187 0 6.374.532 9.56C16.996 70.107 0 87.103 0 108.348c0 2.124 0 3.718.531 5.842 0 1.063 1.062 1.594 1.594 1.594h170.489c1.062 0 2.125-.53 2.125-1.594l1.593-5.842Z" />
            <path d="M205.544 48.863h-2.656c-.531 0-1.062.53-1.593 1.062l-3.718 12.747c-1.593 5.31-1.062 10.623 1.594 13.809 2.655 3.187 6.373 5.31 11.153 5.843l19.652 1.062c.53 0 1.062.53 1.593.53.53.532.53 1.063 0 1.594-.531 1.063-1.062 1.594-2.125 1.594l-20.182 1.062c-11.154.53-22.838 9.56-27.087 20.182l-1.063 4.78c-.531.532 0 1.594 1.063 1.594h70.108c1.062 0 1.593-.531 1.593-1.593 1.062-4.25 2.124-9.03 2.124-13.81 0-27.618-22.838-50.456-50.456-50.456" />
        </svg>
    );
}
