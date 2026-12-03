require 'minitest/autorun'
require 'tmpdir'
require 'rack/mock'
require_relative '../lib/orderdesk/repository'
require_relative '../lib/orderdesk/service'
require_relative '../lib/orderdesk/app'
class AppTest < Minitest::Test
  def test_create_and_reopen
    Dir.mktmpdir do |directory|
      path = File.join(directory, 'orders.json')
      app = Rack::MockRequest.new(OrderDesk::App.new(OrderDesk::Service.new(OrderDesk::Repository.new(path))))
      response = app.post('/api/orders', input: JSON.generate({ 'customer' => ' Alice ', 'lines' => [{ 'sku' => 'pen', 'quantity' => 3 }] }))
      assert_equal 201, response.status
      assert_equal 450, OrderDesk::Repository.new(path).list.first['total_cents']
      assert_equal 400, app.post('/api/orders', input: '{}').status
      assert_equal 1, JSON.parse(app.get('/api/orders').body).length
    end
  end
end
