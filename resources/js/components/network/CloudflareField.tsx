import type { Host } from '@/components/network/hosts';
import { Checkbox } from '@/components/ui/base/checkbox';

/** Whether an internet name goes through Cloudflare. That is set in its DNS record, so the hub can only change it where it keeps one. */
export default function CloudflareField({ host }: { host?: Host }) {
    if (host && host.records.length === 0) {
        return host.proxied && <input type="hidden" name="proxied" value="1" />;
    }

    return (
        <label className="tap-line flex items-center gap-2 text-sm">
            <Checkbox name="proxied" value="1" defaultChecked={host?.proxied} /> Proxy through Cloudflare (set SSL to
            Full (strict))
        </label>
    );
}
