import { router } from '@inertiajs/react';
import { useState } from 'react';

import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Reason from '@/components/ui/Reason';
import SectionHeader from '@/components/ui/SectionHeader';
import type { HarnessChoice } from '@/types/apps';

/** The coding agents every copy of T3 Code carries. */
export default function CodingAgents({ harnesses }: { harnesses: HarnessChoice[] }) {
    const saved = harnesses.filter((harness) => harness.chosen).map((harness) => harness.key);
    const [chosen, setChosen] = useState(saved);
    const [saving, setSaving] = useState(false);
    const unchanged = chosen.join() === saved.join() ? 'Tick or untick an agent to save a change.' : null;
    const pick = (key: string, on: boolean) =>
        setChosen((keys) => harnesses.map((harness) => harness.key).filter((k) => (k === key ? on : keys.includes(k))));
    const save = () =>
        router.put(
            '/ai/harnesses',
            { harnesses: chosen },
            { preserveScroll: true, onStart: () => setSaving(true), onFinish: () => setSaving(false) },
        );

    return (
        <section className="card space-y-3 text-sm" aria-labelledby="coding-agents">
            <SectionHeader
                id="coding-agents"
                title="Coding agents"
                description="Installed in every copy and switched on in T3 Code. Saving redeploys all of them."
            />
            <div role="group" aria-labelledby="coding-agents" className="flex flex-wrap gap-x-6 gap-y-1">
                {harnesses.map((harness) => (
                    <label key={harness.key} className="flex min-h-9 items-center gap-2 pointer-coarse:min-h-11">
                        <Checkbox
                            checked={chosen.includes(harness.key)}
                            onCheckedChange={(on) => pick(harness.key, on)}
                        />
                        {harness.name}
                    </label>
                ))}
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                <Button type="button" variant="ghost" reason={unchanged} disabled={saving} onClick={save}>
                    {saving ? 'Saving…' : 'Save and redeploy'}
                </Button>
                <Reason>{unchanged}</Reason>
            </div>
        </section>
    );
}
