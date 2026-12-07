export interface Item {
  sku: string;
  name: string;
  quantity: number;
  price: number;
}

export function totalValue(items: Item[]): number {
  return items.reduce((sum, item) => sum + item.quantity * item.price, 0);
}

export function lowStock(items: Item[], threshold = 5): Item[] {
  return items.filter((item) => item.quantity < threshold);
}

export function findBySku(items: Item[], sku: string): Item | undefined {
  return items.find((item) => item.sku === sku);
}
