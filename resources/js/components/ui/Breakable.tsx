import { Fragment } from 'react';

/** Longer than this without a separator, a piece may break anywhere: a digest, a key. */
const LONGEST_PIECE = 24;

/** An address, path or image name that wraps after its separators, never in the middle of a word. */
export default function Breakable({ children }: { children: string }) {
    const pieces = children.match(/[^\s./:@_-]*[\s./:@_-]*/g)?.filter(Boolean) ?? [];

    return pieces.map((piece, index) => (
        <Fragment key={index}>
            {piece.length > LONGEST_PIECE ? <span className="wrap-anywhere">{piece}</span> : piece}
            {index < pieces.length - 1 && <wbr />}
        </Fragment>
    ));
}
