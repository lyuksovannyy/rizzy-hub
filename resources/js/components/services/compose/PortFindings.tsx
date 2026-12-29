import { useId, useState } from 'react';

import { FindingSign, findingTone, spoken } from '@/components/network/PortFindingLine';
import { cn } from '@/lib/utils';
import type { PortFinding } from '@/types/ports';

/** Errors before warnings, each in the order of the file. */
const inOrder = (findings: PortFinding[]) =>
    (['error', 'warning'] as const).flatMap((severity) => findings.filter((finding) => finding.severity === severity));

/** What concerns one service: a port it publishes, or one another service publishes as well. */
export const portsOf = (name: string, findings: PortFinding[]) =>
    findings.filter(({ service, other }) => service === name || other === name);

/** The line in a service's own part. A port that another service publishes too stands in that one's part. */
export const blockLineOf = (name: string, { service, block_line }: PortFinding) =>
    service === name ? block_line : null;

/** What the editor marks: each finding that stands on a line. */
export const marksOf = (findings: PortFinding[], lineOf: (finding: PortFinding) => number | null) =>
    findings.flatMap((finding) => {
        const line = lineOf(finding);
        return line === null ? [] : [{ line, severity: finding.severity }];
    });

/** What the hub has against the ports of a Compose text, right under its editor. */
export default function PortFindings({
    findings,
    lineOf,
    onLine,
}: {
    findings: PortFinding[];
    /** The line in the text above, whole file or block. */
    lineOf: (finding: PortFinding) => number | null;
    onLine: (line: number) => void;
}) {
    const id = useId();
    const ordered = inOrder(findings);
    const said = ordered.map(spoken);
    /** What was read out so far: a region says all it holds again when any of it changes. */
    const [heard, setHeard] = useState({ all: [] as string[], news: '' });
    if (said.join('\n') !== heard.all.join('\n')) {
        setHeard({ all: said, news: said.filter((words) => !heard.all.includes(words)).join(' ') });
    }

    return (
        <>
            {/* Always there, or its first words would not be read. Without the lines: every Enter above a port moves them. */}
            <p role="status" className="sr-only">
                {heard.news}
            </p>
            {ordered.length > 0 && (
                <ul aria-label="Ports" className="mt-3 space-y-2 text-sm">
                    {ordered.map((finding, index) => {
                        const line = lineOf(finding);
                        return (
                            <li
                                key={index}
                                className={cn(
                                    'flex gap-x-2',
                                    findingTone[finding.severity],
                                    line !== null && 'max-sm:flex-col sm:items-baseline',
                                )}
                            >
                                <span
                                    className={cn(
                                        'relative flex shrink-0 items-center gap-x-2',
                                        line === null && 'h-[1lh] self-start',
                                    )}
                                >
                                    <FindingSign severity={finding.severity} />
                                    {line !== null && (
                                        <button
                                            type="button"
                                            aria-describedby={`${id}-${index}`}
                                            className="tap self-baseline font-medium tabular-nums underline underline-offset-2"
                                            onClick={() => onLine(line)}
                                        >
                                            Line {line}
                                        </button>
                                    )}
                                </span>
                                <span
                                    id={`${id}-${index}`}
                                    className={cn(
                                        'min-w-0',
                                        line !== null && 'max-sm:pl-5.5 max-sm:pointer-coarse:-mt-2.5',
                                    )}
                                >
                                    {finding.message}
                                </span>
                            </li>
                        );
                    })}
                </ul>
            )}
        </>
    );
}
