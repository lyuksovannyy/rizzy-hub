import { useEffect, useState } from 'react';

import ComposeText from '@/components/services/compose/ComposeText';
import DraftNotice from '@/components/services/compose/DraftNotice';
import EnvironmentText from '@/components/services/compose/EnvironmentText';
import RepositoryFiles from '@/components/services/compose/RepositoryFiles';
import ServiceBlocks from '@/components/services/compose/ServiceBlocks';
import SourceCard from '@/components/services/compose/SourceCard';
import { useComposeBlocks } from '@/components/services/compose/useComposeBlocks';
import type { StackInfo } from '@/components/services/shared';
import type { ServiceTexts } from '@/components/services/useServiceTexts';
import type { EngineChoice } from '@/lib/engines';
import type { GitProvider, GitSource, ProjectService } from '@/types';
import type { ComposeBlock } from '@/types/compose';
import type { ImageStandings } from '@/types/maintenance';

/** Where the Compose file comes from, the services in it, its whole text, and the environment. */
export default function ComposeTab({
    service,
    texts,
    undeployed,
    blocks,
    stack,
    updates,
    busy,
    variables,
    engines,
    git,
    providers,
    active,
}: {
    service: ProjectService;
    texts: ServiceTexts;
    /** What is saved isn't what runs. */
    undeployed: boolean;
    /** The services of the saved file. */
    blocks: ComposeBlock[];
    stack: StackInfo;
    updates: ImageStandings;
    /** Something is going on with the service. */
    busy: boolean;
    variables: string[];
    engines: EngineChoice[];
    git: GitSource | null;
    providers: GitProvider[];
    /** Whether the tab is the open one. */
    active: boolean;
}) {
    const read = useComposeBlocks({
        service: service.uuid,
        texts,
        saved: { blocks, warnings: stack.warnings, ports: stack.ports, error: stack.error },
        active,
    });
    const [note, setNote] = useState<string | null>(null);
    const [showsEnvironment, setShowsEnvironment] = useState(false);
    const edited = texts.dirty.compose || texts.dirty.env;
    // Saved or discarded, what was said about the draft is no longer true.
    useEffect(() => {
        if (!edited) setNote(null);
    }, [edited]);

    // A new service has one thing to do here, so its editor comes first and stays there while it is written.
    const [isNew] = useState(service.compose.trim() === '' && !git);
    const text = (
        <ComposeText
            key="text"
            service={service.uuid}
            deployed={service.status !== 'new'}
            git={git}
            texts={texts}
            read={read}
            variables={variables}
            onOpenEnvironment={() => setShowsEnvironment(true)}
        />
    );
    // Once it came it keeps its place, and with it the button that has the focus.
    const [hasNotice, setHasNotice] = useState(!isNew);
    if (!hasNotice && (edited || texts.opening || texts.lost || texts.other !== null)) setHasNotice(true);

    return (
        <>
            <SourceCard service={service} git={git} providers={providers} unsaved={() => texts.dirty.compose} />
            {git && <RepositoryFiles service={service.uuid} git={git} />}
            {isNew && text}
            {hasNotice && <DraftNotice texts={texts} savedCompose={service.compose} undeployed={undeployed} />}
            <ServiceBlocks
                service={service.uuid}
                texts={texts}
                read={read}
                engines={engines}
                updates={updates}
                busy={busy}
                note={note}
                onNote={setNote}
            />
            {!isNew && text}
            <EnvironmentText texts={texts} open={showsEnvironment} onOpenChange={setShowsEnvironment} />
        </>
    );
}
