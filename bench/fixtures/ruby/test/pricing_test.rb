require 'minitest/autorun'
require_relative '../lib/orderdesk/pricing'
class PricingTest < Minitest::Test
  def test_quantities
    assert_equal 2400, OrderDesk::Pricing.total_cents([{ 'sku' => 'notebook', 'quantity' => 3 }, { 'sku' => 'pen', 'quantity' => 2 }])
  end
  def test_invalid_lines
    [[], [{ 'sku' => 'pen', 'quantity' => 0 }], [{ 'sku' => 'pen', 'quantity' => 1.5 }]].each do |lines|
      assert_raises(ArgumentError) { OrderDesk::Pricing.total_cents(lines) }
    end
  end
end
