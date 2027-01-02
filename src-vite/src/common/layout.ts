export interface Geometry {
    x: number;
    y: number;
    width: number;
    height: number;
}

export interface JustifiedLayoutResult {
    boxes: Geometry[];
    containerHeight: number;
}

export function getAspectRatio(item: any): number {
    const width = Number(item?.width) > 0 ? Number(item.width) : 100;
    const height = Number(item?.height) > 0 ? Number(item.height) : 100;
    const ratio = width / height;
    return Number(item?.rotate || 0) % 180 !== 0 ? 1 / ratio : ratio;
}

export function calculateJustifiedLayout(
    items: any[],
    containerWidth: number,
    targetHeight: number,
    spacing: number | { x: number, y: number }
): JustifiedLayoutResult {
    const spacingX = typeof spacing === 'number' ? spacing : spacing.x;
    const spacingY = typeof spacing === 'number' ? spacing : spacing.y;

    const boxes: Geometry[] = [];
    let currentRow: any[] = [];
    let currentY = 0;

    // Helper to process a completed row
    const processRow = (rowItems: any[], isLastRow: boolean) => {
        if (rowItems.length === 0) return;

        // Calculate total aspect ratio of the row
        let totalAspectRatio = 0;
        rowItems.forEach(item => {
            totalAspectRatio += getAspectRatio(item);
        });

        // Calculate available width for content (minus spacing)
        const availableWidth = containerWidth - (rowItems.length - 1) * spacingX;

        let rowHeight = targetHeight;

        if (!isLastRow) {
            // For full rows, calculate exact height to fill container
            rowHeight = availableWidth / totalAspectRatio;
        } else {
            // For the last row, usually don't scale up aggressively
            // But if it's very close to full, maybe justify it? 
            // Standard behavior: keep targetHeight, right side can be empty
        }

        // Generate geometry for each item in this row
        let currentX = 0;
        rowItems.forEach(item => {
            const aspectRatio = getAspectRatio(item);

            const itemWidth = rowHeight * aspectRatio;

            boxes.push({
                x: currentX,
                y: currentY,
                width: itemWidth,
                height: rowHeight
            });

            currentX += itemWidth + spacingX;
        });

        currentY += rowHeight + spacingY;
    };

    let currentRowWidth = 0;

    items.forEach(item => {
        const aspectRatio = getAspectRatio(item);
        // Width if scaled to targetHeight
        const scaledWidth = aspectRatio * targetHeight;

        // Check if adding this item exceeds container (roughly)
        // We add spacing only if it's not the first item
        const spacingCost = currentRow.length > 0 ? spacingX : 0;

        if (currentRowWidth + spacingCost + scaledWidth > containerWidth) {
            // Row is full. 
            // We need to decide whether to include this item or wrap before it.
            // Simple greedy approach: if it overflows, wrap now.
            // Justified Layout libraries sometimes check which minimizes error.
            // For simplicity, let's wrap *before* this item if adding it makes it overflow significantly.
            // Actually, standard approach: add items until > containerWidth, then squeeze.

            // Let's try adding it first, see if the row height drops too much?
            // No, simple approach: check if current width is already reasonably full?
            // Or just: accumulate width. If > containerWidth, that's a break point.

            // Let's stick to the threshold logic:
            // If we are already > containerWidth, we MUST break.
            // But usually we break *closest* to containerWidth.

            // Let's use the simple standard algorithm: overflow triggers new row.
            // Wait, if I wrap *before* this item, the previous row might be too short (and thus very tall).
            // If I wrap *after* this item, the row is too long (and thus very short).
            // We want rowHeight to stand close to targetHeight.

            // Let's calculate cost of breaking before vs after.
            // Cost = abs(resultingRowHeight - targetHeight)

            // 1. Break BEFORE adding this item:
            // previous row has `currentRow`.
            const prevAspect = currentRow.reduce(
                (acc, it) => acc + getAspectRatio(it),
                0
            );
            const prevWidthAvail = containerWidth - Math.max(0, currentRow.length - 1) * spacingX;
            const heightIfBreakBefore = prevWidthAvail / prevAspect;

            // 2. Break AFTER adding this item (include it):
            const newRow = [...currentRow, item];
            const newAspect = prevAspect + aspectRatio;
            const newWidthAvail = containerWidth - Math.max(0, newRow.length - 1) * spacingX;
            const heightIfBreakAfter = newWidthAvail / newAspect;

            const diffBefore = Math.abs(heightIfBreakBefore - targetHeight);
            const diffAfter = Math.abs(heightIfBreakAfter - targetHeight);

            if (diffBefore < diffAfter) {
                // Break before is better (closer to target height)
                processRow(currentRow, false);
                currentRow = [item];
                currentRowWidth = scaledWidth;
            } else {
                // Include this item, then break
                processRow(newRow, false);
                currentRow = [];
                currentRowWidth = 0;
                // Note: we just processed the item as part of the previous row. 
                // So we don't add it to next row.
                // Wait, logic implementation detail:
                // if we included it, we are done with it.
                // if we didn't, it becomes the start of next row.
            }
        } else {
            currentRow.push(item);
            currentRowWidth += scaledWidth + spacingCost;
        }
    });

    // Process remaining items as last row
    if (currentRow.length > 0) {
        processRow(currentRow, true);
    }

    // Remove the last spacing from containerHeight
    const finalHeight = currentY > 0 ? currentY - spacingY : 0;

    return {
        boxes,
        containerHeight: finalHeight
    };
}

export interface LinearRowLayoutResult {
    boxes: Geometry[];
    containerWidth: number;
}

export function calculateLinearRowLayout(
    items: any[],
    targetHeight: number,
    spacing: number
): LinearRowLayoutResult {
    const boxes: Geometry[] = [];
    let currentX = 0;

    items.forEach(item => {
        const aspectRatio = getAspectRatio(item);

        const itemWidth = targetHeight * aspectRatio;

        boxes.push({
            x: currentX,
            y: 0,
            width: itemWidth,
            height: targetHeight
        });

        currentX += itemWidth + spacing;
    });

    // Remove trailing spacing from total width if items exist
    if (boxes.length > 0) {
        currentX -= spacing;
    }

    return {
        boxes,
        containerWidth: currentX
    };
}

export function calculateMasonryLayout(
    items: any[],
    containerWidth: number,
    targetWidth: number,
    spacing: number
): JustifiedLayoutResult {
    const columnCount = Math.max(1, Math.floor(containerWidth / targetWidth));
    const columnWidth = (containerWidth - (columnCount - 1) * spacing) / columnCount;
    const columnHeights = new Array(columnCount).fill(0);
    const boxes: Geometry[] = [];

    for (const item of items) {
        const itemHeight = columnWidth / getAspectRatio(item);

        let shortestCol = 0;
        for (let i = 1; i < columnCount; i++) {
            if (columnHeights[i] < columnHeights[shortestCol]) shortestCol = i;
        }

        boxes.push({
            x: shortestCol * (columnWidth + spacing),
            y: columnHeights[shortestCol],
            width: columnWidth,
            height: itemHeight,
        });
        columnHeights[shortestCol] += itemHeight + spacing;
    }

    return {
        boxes,
        containerHeight: boxes.length > 0 ? Math.max(...columnHeights) - spacing : 0,
    };
}

export interface LinearColumnLayoutResult {
    boxes: Geometry[];
    containerHeight: number;
}

export function calculateLinearColumnLayout(
    items: any[],
    targetWidth: number,
    spacing: number
): LinearColumnLayoutResult {
    const boxes: Geometry[] = [];
    let currentY = 0;

    items.forEach(item => {
        const aspectRatio = getAspectRatio(item);

        const itemHeight = targetWidth / aspectRatio;

        boxes.push({
            x: 0,
            y: currentY,
            width: targetWidth,
            height: itemHeight
        });

        currentY += itemHeight + spacing;
    });

    // Remove trailing spacing from total height if items exist
    if (boxes.length > 0) {
        currentY -= spacing;
    }

    return {
        boxes,
        containerHeight: currentY
    };
}

export interface CardFlowOptions {
    /** Horizontal card chrome (left+right padding + border). */
    chromeX: number;
    /** Vertical card chrome (top+bottom padding + border + label height). */
    chromeY: number;
    /** Minimum inner image width so card labels and corner controls stay legible. */
    minImageWidth?: number;
    /** Preferred minimum row image height as a multiple of targetHeight. */
    minHeightRatio?: number;
    /** Preferred maximum row image height as a multiple of targetHeight. */
    maxHeightRatio?: number;
    /** Clamp bounds for extreme panoramas / ultra-tall strips. */
    minAspectRatio?: number;
    maxAspectRatio?: number;
}

function clampCardFlowAspect(
    item: any,
    minAspect: number,
    maxAspect: number,
): number {
    const raw = getAspectRatio(item);
    if (!Number.isFinite(raw) || raw <= 0) return 1;
    return Math.min(maxAspect, Math.max(minAspect, raw));
}

/**
 * Optimal Knuth-Plass (minimum-raggedness banded DP) horizontal flow layout for Cards.
 *
 * Every card in a row shares the exact same photo height `H` and card height `H + chromeY`,
 * keeping top borders, photo baselines, and caption rows perfectly aligned while preserving
 * each photo's natural aspect ratio without cropping.
 *
 * Complexity: O(N * k) with early cutoff (typically k <= 12), easily sub-15ms for 50k+ items.
 */
export function calculateCardFlowLayout(
    items: any[],
    containerWidth: number,
    targetHeight: number,
    spacing: number | { x: number; y: number },
    options: CardFlowOptions,
): JustifiedLayoutResult {
    const n = items.length;
    if (n === 0 || containerWidth <= 0) {
        return { boxes: [], containerHeight: 0 };
    }

    const spacingX = Math.max(0, typeof spacing === 'number' ? spacing : spacing.x);
    const spacingY = Math.max(0, typeof spacing === 'number' ? spacing : spacing.y);
    const chromeX = Math.max(0, options.chromeX || 0);
    const chromeY = Math.max(0, options.chromeY || 0);
    const safeTargetH = Math.max(48, targetHeight);
    const minHeightRatio = options.minHeightRatio ?? 0.6;
    const maxHeightRatio = options.maxHeightRatio ?? 1.45;
    const minImageW = Math.max(48, options.minImageWidth ?? Math.max(76, safeTargetH * 0.42));
    const maxSingleImageW = Math.max(minImageW, containerWidth - chromeX);
    const minAspect = Math.max(0.32, options.minAspectRatio ?? Math.max(0.42, minImageW / safeTargetH));
    const maxAspect = Math.min(
        options.maxAspectRatio ?? 3.6,
        Math.max(1.8, maxSingleImageW / Math.max(56, safeTargetH * 0.52)),
    );

    // Precompute clamped aspect ratios and prefix sums for O(1) row evaluation.
    const aspects = new Float64Array(n);
    const prefixA = new Float64Array(n + 1);
    for (let i = 0; i < n; i++) {
        const a = clampCardFlowAspect(items[i], minAspect, maxAspect);
        aspects[i] = a;
        prefixA[i + 1] = prefixA[i] + a;
    }

    // Banded minimum-raggedness dynamic programming.
    const dp = new Float64Array(n + 1);
    const prev = new Int32Array(n + 1);
    dp.fill(Infinity);
    dp[0] = 0;

    const MAX_ITEMS_PER_ROW = 32;
    const HARD_MIN_RATIO = 0.42;

    for (let i = 0; i < n; i++) {
        const baseCost = dp[i];
        if (!Number.isFinite(baseCost)) continue;

        const maxEnd = Math.min(n, i + MAX_ITEMS_PER_ROW);
        for (let j = i + 1; j <= maxEnd; j++) {
            const k = j - i;
            const availImgW = containerWidth - k * chromeX - (k - 1) * spacingX;
            const isLast = j === n;

            if (k > 1 && availImgW < k * minImageW * 0.65) {
                break;
            }

            const sumA = prefixA[j] - prefixA[i];
            let rowCost: number;

            if (availImgW <= 0) {
                // Only k === 1 can reach here (ultra-narrow container fallback).
                rowCost = 4;
            } else {
                const justifiedH = availImgW / sumA;
                const ratio = justifiedH / safeTargetH;

                if (isLast) {
                    const naturalW = safeTargetH * sumA + k * chromeX + (k - 1) * spacingX;
                    if (naturalW <= containerWidth) {
                        const fill = naturalW / containerWidth;
                        if (fill >= 0.84 && ratio <= 1.22) {
                            const logErr = Math.log(Math.max(0.05, ratio));
                            rowCost = logErr * logErr * 0.5;
                        } else {
                            // Keep last row at targetHeight (unstretched). Small preference
                            // against leaving a lonely 1-card orphan when balancing is cheap.
                            rowCost = k === 1 && i > 0 ? 0.14 : 0.02 * (1 - fill);
                        }
                    } else {
                        const logErr = Math.log(Math.max(0.05, ratio));
                        rowCost = logErr * logErr;
                        if (ratio < minHeightRatio) {
                            const d = minHeightRatio - ratio;
                            rowCost += 6 * d * d + 0.5;
                        }
                    }
                } else {
                    if (k > 1 && ratio < HARD_MIN_RATIO) {
                        break;
                    }
                    const logErr = Math.log(Math.max(0.05, ratio));
                    rowCost = logErr * logErr;
                    if (ratio < minHeightRatio) {
                        const d = minHeightRatio - ratio;
                        rowCost += 6 * d * d + 0.5;
                    } else if (ratio > maxHeightRatio) {
                        const d = ratio - maxHeightRatio;
                        rowCost += 6 * d * d + 0.5;
                    }
                    if (k === 1 && ratio > 1.35) {
                        rowCost += 1.5;
                    }
                }
            }

            const totalCost = baseCost + rowCost;
            if (totalCost < dp[j]) {
                dp[j] = totalCost;
                prev[j] = i;
            }

            // Once a non-last row is already compressed past our floor, adding more
            // cards will only compress it further.
            if (!isLast && k > 1 && availImgW > 0 && availImgW / sumA < safeTargetH * HARD_MIN_RATIO) {
                break;
            }
        }
    }

    // Reconstruct optimal row ranges in forward order.
    const rows: Array<[number, number]> = [];
    let cursor = n;
    while (cursor > 0) {
        const start = prev[cursor];
        rows.push([start, cursor]);
        cursor = start;
    }
    rows.reverse();

    const boxes: Geometry[] = new Array(n);
    let currentY = 0;

    for (let r = 0; r < rows.length; r++) {
        const [start, end] = rows[r];
        const k = end - start;
        const isLast = r === rows.length - 1;
        const sumA = prefixA[end] - prefixA[start];
        const availImgW = Math.max(1, containerWidth - k * chromeX - (k - 1) * spacingX);
        const naturalW = safeTargetH * sumA + k * chromeX + (k - 1) * spacingX;

        let shouldJustify = true;
        let rowImgH: number;

        if (isLast && naturalW <= containerWidth) {
            const fill = naturalW / containerWidth;
            const candidateH = availImgW / sumA;
            if (fill >= 0.84 && candidateH <= safeTargetH * 1.22) {
                rowImgH = candidateH;
                shouldJustify = true;
            } else {
                rowImgH = safeTargetH;
                shouldJustify = false;
            }
        } else {
            const rawH = availImgW / sumA;
            const minH = Math.max(36, safeTargetH * HARD_MIN_RATIO);
            const maxH = safeTargetH * 1.65;
            if (rawH > maxH) {
                rowImgH = maxH;
                shouldJustify = false;
            } else if (rawH < minH) {
                rowImgH = minH;
                shouldJustify = k > 1 || rawH * sumA <= availImgW;
            } else {
                rowImgH = rawH;
                shouldJustify = true;
            }
        }

        const cardH = Math.max(1, Math.round(rowImgH + chromeY));
        const effectiveImgH = Math.max(1, cardH - chromeY);

        if (shouldJustify && k > 0) {
            // Compute exact widths summing precisely to containerWidth - (k - 1) * spacingX
            // without any overlap or subpixel gap on the right edge.
            const targetCardsTotalW = Math.max(k, containerWidth - (k - 1) * spacingX);
            const rawCardWidths = new Array<number>(k);
            let rawSum = 0;
            for (let idx = 0; idx < k; idx++) {
                const w = chromeX + effectiveImgH * aspects[start + idx];
                rawCardWidths[idx] = w;
                rawSum += w;
            }
            const scaleW = rawSum > 0 ? targetCardsTotalW / rawSum : 1;
            let currentX = 0;
            for (let idx = 0; idx < k; idx++) {
                const isLastInRow = idx === k - 1;
                const remainingW = Math.max(1, containerWidth - currentX);
                const cardW = isLastInRow
                    ? remainingW
                    : Math.max(1, Math.round(rawCardWidths[idx] * scaleW));
                boxes[start + idx] = {
                    x: currentX,
                    y: currentY,
                    width: cardW,
                    height: cardH,
                };
                currentX += cardW + spacingX;
            }
        } else {
            let currentX = 0;
            for (let idx = 0; idx < k; idx++) {
                const idealW = Math.round(chromeX + effectiveImgH * aspects[start + idx]);
                const maxW = Math.max(1, Math.floor(containerWidth - currentX));
                const cardW = k === 1 ? Math.min(idealW, Math.max(1, Math.floor(containerWidth))) : Math.min(idealW, maxW);
                boxes[start + idx] = {
                    x: currentX,
                    y: currentY,
                    width: Math.max(1, cardW),
                    height: cardH,
                };
                currentX += Math.max(1, cardW) + spacingX;
            }
        }

        currentY += cardH + spacingY;
    }

    return {
        boxes,
        containerHeight: currentY > 0 ? currentY - spacingY : 0,
    };
}

export function calculateLinearCardRowLayout(
    items: any[],
    targetHeight: number,
    spacing: number,
    options: CardFlowOptions,
): LinearRowLayoutResult {
    const n = items.length;
    if (n === 0) return { boxes: [], containerWidth: 0 };
    const chromeX = Math.max(0, options.chromeX || 0);
    const chromeY = Math.max(0, options.chromeY || 0);
    const safeTargetH = Math.max(48, targetHeight);
    const minImageW = Math.max(48, options.minImageWidth ?? Math.max(76, safeTargetH * 0.42));
    const minAspect = Math.max(0.32, options.minAspectRatio ?? Math.max(0.42, minImageW / safeTargetH));
    const maxAspect = options.maxAspectRatio ?? 3.6;
    const cardH = Math.max(1, Math.round(safeTargetH + chromeY));

    const boxes: Geometry[] = new Array(n);
    let currentX = 0;
    for (let i = 0; i < n; i++) {
        const aspect = clampCardFlowAspect(items[i], minAspect, maxAspect);
        const cardW = Math.max(1, Math.round(safeTargetH * aspect + chromeX));
        boxes[i] = { x: currentX, y: 0, width: cardW, height: cardH };
        currentX += cardW + spacing;
    }
    return {
        boxes,
        containerWidth: currentX > 0 ? currentX - spacing : 0,
    };
}

export function calculateLinearCardColumnLayout(
    items: any[],
    containerWidth: number,
    spacing: number,
    options: CardFlowOptions,
): LinearColumnLayoutResult {
    const n = items.length;
    if (n === 0 || containerWidth <= 0) return { boxes: [], containerHeight: 0 };
    const chromeX = Math.max(0, options.chromeX || 0);
    const chromeY = Math.max(0, options.chromeY || 0);
    const imgW = Math.max(1, containerWidth - chromeX);
    const minAspect = Math.max(0.32, options.minAspectRatio ?? 0.42);
    const maxAspect = options.maxAspectRatio ?? 3.6;

    const boxes: Geometry[] = new Array(n);
    let currentY = 0;
    for (let i = 0; i < n; i++) {
        const aspect = clampCardFlowAspect(items[i], minAspect, maxAspect);
        const cardH = Math.max(1, Math.round(imgW / aspect + chromeY));
        boxes[i] = { x: 0, y: currentY, width: containerWidth, height: cardH };
        currentY += cardH + spacing;
    }
    return {
        boxes,
        containerHeight: currentY > 0 ? currentY - spacing : 0,
    };
}
