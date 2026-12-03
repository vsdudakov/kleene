module OrderDesk
  module Pricing
    PRICES = { 'notebook' => 700, 'pen' => 150 }.freeze
    def self.total_cents(lines)
      raise ArgumentError, 'Order needs items' unless lines.is_a?(Array) && !lines.empty?
      lines.sum do |line|
        quantity = line.fetch('quantity')
        raise ArgumentError, 'Invalid quantity' unless quantity.is_a?(Integer) && quantity.positive?
        price = PRICES.fetch(line.fetch('sku'))
        price * quantity
      end
    end
  end
end
